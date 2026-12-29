"""Separate verification, release, allocation and instruction campaigns. Run at repo root."""

import argparse
import filecmp
import hashlib
import itertools
import json
import os
import re
import subprocess
import tempfile
from pathlib import Path

FEATURES = {
    "base": "",
    "c1": ",compile-typed-dag",
    "c2": ",compile-direct-avro",
    "c3": ",compile-direct-arrow",
}
GUARDS = ["guard_clean", "guard_first", "guard_last", "guard_depth"]
CASES = {
    "json": "real_claims_pq real_x1818_l26_def syn_sc_narrow",
    "avro": """guard_clean guard_first guard_last guard_depth real_pp_claims_30 syn_sc_claims real_claims_pq real_x1818_l12_wiki
          real_x1818_l26_def real_x1818_l12_def syn_sc_entities syn_wide_collision_500
          syn_wide_norewrite_2000 syn_sc_narrow syn_sc_events real_labels_pq_forced""",
    "metadata": """real_claims_pq real_x1818_l12_def syn_wide_norewrite_2000
              syn_deep_12_norewrite real_prune_sensors syn_sc_claims""",
    "pipe": """real_claims_pq real_x1818_l12_wiki syn_sc_claims real_x1818_l12_def
          syn_wide_norewrite_2000 syn_deep_12_norewrite real_prune_sensors syn_sc_narrow
          syn_sc_events real_labels_pq_map syn_sc_labels""",
}


# All the remaining converter fallbacks observed during verification of the
# isolated writer. Additional negative controls, never counted as wins.
DECLINES = ["syn_sc_usual", "syn_many_unions_100", "syn_many_unions_100_nowrap"]


def timed_cases(consumer, isolated):
    cases = CASES[consumer].split()
    if isolated and consumer == "avro":
        cases.extend(DECLINES)
    return cases


def sha(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def build(out, arms, alloc):
    env = dict(
        os.environ,
        CARGO_PROFILE_RELEASE_LTO="false",
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS="16",
    )
    for arm in arms:
        name = arm + ("-alloc" if alloc else "")
        cmd = [
            "cargo",
            "rustc",
            "--locked",
            "--release",
            "-p",
            "genson-core",
            "--example",
            "finalise_bench",
            "--features",
            "finalise-bench"
            + (",record-avro" if arm == "record" else FEATURES[arm])
            + (",alloc-stats" if alloc else ""),
            "--",
            "-Cstrip=none",
        ]
        subprocess.run(cmd, env=env, check=True)
        exe = out / name
        target = Path(env.get("CARGO_TARGET_DIR", "target"))
        subprocess.run(
            ["cp", target / "release/examples/finalise_bench", exe], check=True
        )
        symbols = subprocess.check_output(["nm", "-C", exe], text=True)
        assert symbols.count("finalise_bench::bench_impl::lifetime_window") == 1
        print(json.dumps({"arm": name, "sha256": sha(exe), "command": cmd}), flush=True)


def run(out, arm, corpus, consumer, threads, mode, tmp, native=0):
    exe = out / (arm + ("-alloc" if mode == "alloc" else ""))
    verify = mode == "verify"
    prefix = tmp / arm
    env = {k: v for k, v in os.environ.items() if not k.startswith("GENSON_")}
    env.update(RAYON_NUM_THREADS=str(threads), FINALISE_EVIDENCE=str(prefix))
    cmd = [
        exe,
        "--mode",
        "verify" if verify else "lifetime",
        "--consumer",
        consumer,
        "--corpus",
        corpus,
        "--native",
        str(native),
    ]
    if mode == "ir":
        cg = tmp / "cg"
        cmd = [
            "valgrind",
            "--tool=callgrind",
            "--collect-atstart=no",
            "--toggle-collect=finalise_bench::bench_impl::lifetime_window",
            "--callgrind-out-file=" + str(cg),
            "--quiet",
            *cmd,
        ]
    data = json.loads(subprocess.check_output(cmd, env=env))
    assert data["threads"] == threads
    if mode == "ir":
        raw = cg.read_text()
        data["ir"] = int(re.search(r"^summary: (\d+)", raw, re.MULTILINE)[1])
        assert data["ir"] > 10000 and "lifetime_window" in raw
    if verify:
        for key in ["cpu_us", "wall_ns", "drain_ns", "rss_kib", "heap"]:
            del data[key]
        for ext in [".schema", ".ipc"]:
            path = prefix.with_suffix(ext)
            data[ext[1:] + "_sha256"] = sha(path)
            if arm != "base":
                assert filecmp.cmp(tmp / ("base" + ext), path, shallow=False), (
                    corpus,
                    consumer,
                    arm,
                    native,
                    ext,
                )
    else:
        assert data["error"] is None, (corpus, consumer, arm, data["error"])
        assert (data["heap"] is not None) == (mode == "alloc")
        for key in [
            "schema_hash",
            "decode_hash",
            "schema_bytes",
            "decode_bytes",
            "error",
        ]:
            del data[key]
        if mode != "wall":
            for key in ["cpu_us", "wall_ns", "drain_ns", "rss_kib"]:
                del data[key]
        if mode != "alloc":
            del data["heap"]
    return dict(corpus=corpus, consumer=consumer, arm=arm, native=native, **data)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "mode", choices=["build", "build-alloc", "verify", "wall", "alloc", "ir"]
    )
    parser.add_argument("out", type=Path)
    parser.add_argument("--arms", nargs="+", default=list(FEATURES))
    parser.add_argument("--corpora", nargs="+")
    parser.add_argument("--consumers", nargs="+", default=list(CASES))
    parser.add_argument("--threads", nargs="+", type=int)
    parser.add_argument("--pairs", type=int, default=4)
    args = parser.parse_args()
    args.out.mkdir(exist_ok=True, parents=True)
    mode = args.mode
    if mode.startswith("build"):
        return build(args.out, args.arms, mode == "build-alloc")
    widths = args.threads or ([1] if mode == "ir" else [1, 4])
    all_cases = (
        subprocess.check_output([args.out / "base", "--list"], text=True).split()
        + GUARDS
    )
    with tempfile.TemporaryDirectory() as td:
        for consumer in args.consumers:
            cases = args.corpora or (
                all_cases
                if mode == "verify"
                else timed_cases(consumer, "record" in args.arms)
            )
            natives = (
                [0, 1] if consumer in ("pipe", "metadata") and mode == "verify" else [0]
            )
            arms = [
                a
                for a in args.arms
                if consumer in ("pipe", "metadata")
                or mode == "verify"
                or (a != "c3" and (consumer != "json" or a != "c2"))
            ]
            for case, width, native in itertools.product(cases, widths, natives):
                if mode == "verify":
                    assert arms[0] == "base"
                order = (arms + arms[::-1]) * args.pairs if mode == "wall" else arms
                expected = None
                for i, arm in enumerate(order):
                    data = run(
                        args.out, arm, case, consumer, width, mode, Path(td), native
                    )
                    result = (data["processed"], data["decoded"], data.get("error"))
                    if expected is None:
                        expected = result
                    assert result == expected, (case, consumer, arm, result, expected)
                    if mode == "wall":
                        data["round"] = i // len(arms)
                    print(json.dumps(data, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main()
