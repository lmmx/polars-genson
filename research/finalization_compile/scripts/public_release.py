"""Check public Avro calls on unmodified library sources and the stock release profile."""

import argparse
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path
from statistics import median

from check_lifetime import load
from lifetime import DECLINES, GUARDS, sha

HERE = Path(__file__).resolve().parent
BASE = "8c359c3d1eb25560b3bb33e8a8bb226d42b99e56"
RECORD = "27dd714e75ef560275b53cb0dced58986e1781c0"
ARMS = {
    "base": (BASE, "avro"),
    "off": (RECORD, "avro"),
    "record": (RECORD, "record-avro"),
}
CASES = [
    "real_x1818_l12_def",
    "real_x1818_l26_def",
    "real_x1818_l12_wiki",
    "syn_sc_entities",
    "syn_wide_collision_500",
    "syn_wide_norewrite_2000",
    "syn_sc_claims",
    "syn_sc_narrow",
    *GUARDS,
    *DECLINES,
]


def source():
    # Reuse the same deterministic generator and checked-in fixtures. These
    # particular workloads need only the avro feature, never the Parquet reader.
    text = (HERE.parents[2] / "genson-core/examples/finalise_bench.rs").read_text()

    def between(a, b):
        start = text.index(a)
        return text[start : text.index(b, start)]

    return (
        "#![allow(dead_code)]\n"
        + between(
            "    use std::collections::HashSet;",
            "    use genson_core::finalise_probe::{",
        )
        + between(
            "    use genson_core::{infer_json_schema_from_strings,",
            "    fn read_parquet_col(",
        )
        + "fn read_parquet_col(_: &str, _: &str) -> Vec<String> {unreachable!()}\n"
        + between("    pub struct CorpusSpec", "    fn measured<")
        + between("    fn rusage()", "    fn stages_json(")
        + (HERE / "joined.rs").read_text()
    )


def build(folder):
    folder.mkdir(parents=True, exist_ok=True)
    env = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("CARGO_PROFILE_", "RUSTFLAGS"))
    }
    env["CARGO_TARGET_DIR"] = str(folder.resolve() / "target")
    for arm, (pin, feature) in ARMS.items():
        with tempfile.TemporaryDirectory() as td:
            repo = Path(td) / "tree"
            subprocess.run(
                ["git", "worktree", "add", "-q", "--detach", repo, pin], check=True
            )
            path = repo / "genson-core/examples/joined.rs"
            try:
                path.write_text(source())
                cmd = [
                    "cargo",
                    "build",
                    "--locked",
                    "--release",
                    "-p",
                    "genson-core",
                    "--features",
                    feature,
                    "--example",
                    "joined",
                ]
                subprocess.run(cmd, cwd=repo, env=env, check=True)
                subprocess.run(
                    ["git", "diff", "--exit-code", "HEAD"], cwd=repo, check=True
                )
                target = folder / arm
                subprocess.run(
                    ["cp", folder / "target/release/examples/joined", target],
                    check=True,
                )
                print(
                    json.dumps(
                        {
                            "arm": arm,
                            "pin": pin,
                            "command": cmd,
                            "sha256": sha(target),
                            "example_sha256": sha(path),
                        }
                    ),
                    flush=True,
                )
            finally:
                path.unlink(missing_ok=True)
                subprocess.run(["git", "worktree", "remove", repo], check=True)


def run(folder, mode, cases, pairs):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GENSON_")}
    for case in cases:
        for width in [1, 4]:
            env["RAYON_NUM_THREADS"] = str(width)
            order = list(ARMS)
            if mode == "wall":
                order = (order + order[::-1]) * pairs
            ref = None
            for i, arm in enumerate(order):
                raw = subprocess.check_output([folder / arm, case, mode], env=env)
                if mode == "verify":
                    assert raw
                    if ref is None:
                        ref = raw
                    assert raw == ref, (case, width, arm)
                    data = {
                        "schema_sha256": hashlib.sha256(raw).hexdigest(),
                        "threads": width,
                    }
                else:
                    data = json.loads(raw)
                    assert data["threads"] == width
                    data["round"] = i // len(ARMS)
                print(
                    json.dumps(
                        {
                            "arm": arm,
                            "corpus": case,
                            "consumer": "avro",
                            "native": 0,
                            **data,
                        },
                        separators=(",", ":"),
                    ),
                    flush=True,
                )


def check(folder, campaign):
    pins = list(map(json.loads, (folder / "binaries.jsonl").read_text().splitlines()))
    assert [(r["arm"], r["pin"]) for r in pins] == [(k, v[0]) for k, v in ARMS.items()]
    for r in pins:
        assert r["example_sha256"] == hashlib.sha256(source().encode()).hexdigest()
        if (folder / r["arm"]).exists():
            assert sha(folder / r["arm"]) == r["sha256"]
    ref = load(campaign, "verify")
    verify = load(folder, "verify")
    wall = load(folder, "wall")
    assert (
        verify.keys()
        == wall.keys()
        == {("avro", case, t, 0) for case in CASES for t in [1, 4]}
    )
    print(
        "case,threads,arm,wall_ms,cpu_ms,rss_MiB,wall_base_pct,wall_off_pct,cpu_base_pct,rss_base_pct,wins_base,n"
    )
    for key, arms in sorted(wall.items()):
        assert list(arms) == list(verify[key]) == list(ARMS)
        stats = {}
        for arm, samples in arms.items():
            expected = ref[key]["base" if arm == "off" else arm][0]
            assert verify[key][arm][0]["schema_sha256"] == expected["schema_sha256"]
            assert len(samples) >= 8
            assert all(r["processed"] == expected["processed"] for r in samples)
            stats[arm] = [
                median(r[k] for r in samples) / div
                for k, div in [("wall_ns", 1e6), ("cpu_us", 1e3), ("rss_kib", 1024)]
            ]
        for arm, values in stats.items():
            wins = sum(
                a["wall_ns"] < b["wall_ns"]
                for a, b in zip(arms[arm], arms["base"], strict=True)
            )
            changes = [
                (values[i] / stats[other][i] - 1) * 100
                for other, i in [("base", 0), ("off", 0), ("base", 1), ("base", 2)]
            ]
            print(
                key[1],
                key[2],
                arm,
                *(round(x, 4) for x in values),
                *(round(x, 2) for x in changes),
                wins,
                len(arms[arm]),
                sep=",",
            )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("mode", choices=["build", "verify", "wall", "check"])
    p.add_argument("folder", type=Path)
    p.add_argument("--campaign", type=Path)
    p.add_argument("--corpora", nargs="+", default=CASES)
    p.add_argument("--pairs", type=int, default=4)
    args = p.parse_args()
    if args.mode == "build":
        build(args.folder)
    elif args.mode == "check":
        check(args.folder, args.campaign)
    else:
        run(args.folder, args.mode, args.corpora, args.pairs)
