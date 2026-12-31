"""Time the builds against each other and judge the result by limits.json. Standard library only.

    run.py measure --cpus 0,1,.. --work DIR --out DIR pub=PYTHON ctl=PYTHON new=PYTHON
    run.py judge OUT            writes OUT/verdict.json and prints the report

`measure` runs each case at each thread count in rounds. A round is one fresh process of each build,
one after another, and the order turns by one each round. Every process is one line of raw.jsonl.
"""

import argparse
import collections
import itertools
import json
import math
import os
import statistics
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
LIMITS = json.loads((HERE / "limits.json").read_text())


def cells(threads):
    for t, (case, c) in itertools.product(threads, LIMITS["cases"].items()):
        yield case, t, ["pub", "ctl", "new"] if c.get("control") else ["pub", "new"]


def measure(a):
    builds = dict(b.split("=", 1) for b in a.builds)
    cpus = a.cpus.split(",") if a.cpus else []
    out = open(a.out / "raw.jsonl", "a", buffering=1)
    keep = {
        k: v
        for k, v in os.environ.items()
        if not k.startswith(("GENSON_", "PYTHON", "MALLOC_"))
    }
    began = time.time()
    for t in a.threads:
        for case, _, arms in cells([t]):
            if a.only and not any(x in case for x in a.only):
                continue
            for r in range(a.rounds):
                for arm in arms[r % len(arms) :] + arms[: r % len(arms)]:
                    scratch = a.work / "scratch"
                    subprocess.run(["rm", "-rf", scratch], check=True)
                    scratch.mkdir()
                    pin = ["taskset", "-c", ",".join(cpus[:t])] if cpus else []
                    # `timeout` ends one that hangs (124), so the machine is not held
                    p = subprocess.run(
                        [
                            "timeout",
                            "300",
                            *pin,
                            builds[arm],
                            "-I",
                            HERE / "case.py",
                            case,
                            HERE / "data",
                            a.work / "made",
                            scratch,
                        ],
                        env=keep
                        | {"RAYON_NUM_THREADS": str(t), "POLARS_MAX_THREADS": str(t)},
                        capture_output=True,
                        text=True,
                    )
                    row = {"case": case, "threads": t, "round": r, "build": arm}
                    if p.returncode:  # judge() decides what it means
                        died = {"died": p.returncode, "stderr": p.stderr[-600:]}
                        out.write(json.dumps(row | died) + "\n")
                        sys.exit(
                            f"{case} {t}T {arm} did not finish ({p.returncode}): {p.stderr[-600:]}"
                        )
                    out.write(
                        json.dumps(row | json.loads(p.stdout.splitlines()[-1])) + "\n"
                    )
        print(f"{t}T done after {time.time() - began:.0f} s", flush=True)


def stop(why):
    print(f"INCOMPLETE: {why}")
    sys.exit(1)


def gmean(x):
    return math.exp(statistics.fmean(map(math.log, x)))


def judge(out, rounds, threads, only=()):
    by = collections.defaultdict(dict)
    for line in open(out / "raw.jsonl"):
        r = json.loads(line)
        if "died" in r:
            what = f"{r['case']} {r['threads']}T round {r['round']}: a process of {r['build']} died ({r['died']})"
            ok = [x for x in by[r["case"], r["threads"], "pub"].values()]
            if (
                r["build"] != "new" or not ok
            ):  # the published one has not been seen to finish here
                stop(what)
            result = {
                "verdict": "FAIL",
                "wrong": [what + ", where the published one finished"],
                "stderr": r["stderr"],
            }
            (out / "verdict.json").write_text(json.dumps(result, indent=1))
            print(f"WRONG: {result['wrong'][0]}\nFAIL")
            return
        if r["round"] in by[r["case"], r["threads"], r["build"]]:
            stop(f"{r['case']} {r['threads']}T {r['build']} round {r['round']} twice")
        by[r["case"], r["threads"], r["build"]][r["round"]] = r
    wrong, over, table = [], [], []
    want = [c for c in cells(threads) if not only or any(x in c[0] for x in only)]
    asked = {(case, t, arm) for case, t, arms in want for arm in arms}
    if by.keys() != asked or any(by[k].keys() != set(range(rounds)) for k in asked):
        missing = [k for k in asked if by.get(k, {}).keys() != set(range(rounds))]
        stop(
            f"missing or unregistered rounds, such as {(missing or list(by.keys() - asked))[0]}"
        )
    for case, t, arms in want:
        spec, runs = (
            LIMITS["cases"][case],
            {arm: [by[case, t, arm][r] for r in range(rounds)] for arm in arms},
        )
        every = [r for x in runs.values() for r in x]
        if len({(r["sha"], r["bytes"], r["error"], r["rows"]) for r in every}) != 1:
            wrong.append(f"{case} {t}T: the builds' outputs differ")
        if bool(every[0]["error"]) != bool(spec.get("error")):
            wrong.append(
                f"{case} {t}T: error {every[0]['error']!r}, registered: {bool(spec.get('error'))}"
            )
        for r in every:
            if r["routes"] != (spec["routes"] if r["build"] == "new" else None):
                wrong.append(
                    f"{case} {t}T round {r['round']}: {r['build']} read the rows {r['routes']}, registered {spec['routes']}"
                )
        # one number a process, the median of its calls, then the median over rounds
        m = {arm: [statistics.median(r["wall"]) for r in x] for arm, x in runs.items()}
        u = {arm: [statistics.median(r["cpu"]) for r in x] for arm, x in runs.items()}
        mb = {
            arm: statistics.median(r["peak_mb"] for r in x) for arm, x in runs.items()
        }
        w = {arm: statistics.median(x) for arm, x in m.items()}
        row = dict(
            case=case,
            threads=t,
            ms=w,
            ratio={k: w["new"] / w[k] for k in arms if k != "new"},
            cpu_ratio={
                k: statistics.median(u["new"]) / statistics.median(u[k])
                for k in arms
                if k != "new"
            },
            peak_mb=mb,
            spread={k: (max(x) - min(x)) / statistics.median(x) for k, x in m.items()},
        )
        table.append(row)
        L = LIMITS["review_if_over"]
        for k, x in row["ratio"].items():  # against either build of 1.7.1
            if x > L["time_ratio"] and w["new"] - w[k] > L["time_ms"]:
                n = sum(p > q for p, q in zip(m["new"], m[k]))
                over.append(
                    f"{case} {t}T, {k}: {w[k]:.1f} to {w['new']:.1f} ms ({x - 1:+.1%}), slower in {n} of {rounds} rounds"
                )
            if (
                mb["new"] > mb[k] * L["memory_ratio"]
                and mb["new"] - mb[k] > L["memory_mb"]
            ):
                over.append(
                    f"{case} {t}T, {k}: peak memory {mb[k]:.0f} to {mb['new']:.0f} MB"
                )
    gains, short = [], []
    for t in threads:
        wd = [r for r in table if r["threads"] == t and r["case"].startswith("wd/")]
        groups = {"all Wikidata calls": wd} | {
            c: [r for r in wd if r["case"].split("/")[2] == c]
            for c in ("labels", "descriptions", "aliases", "sitelinks", "claims")
        }
        for g, rows in groups.items():
            if not rows:
                continue
            x = {k: gmean([r["ratio"][k] for r in rows]) for k in ("pub", "ctl")}
            need = LIMITS["gain"]["all" if g.startswith("all") else "each_column"]
            gains.append(dict(threads=t, group=g, ratio=x, limit=need))
            if max(x.values()) > need:
                short.append(
                    f"{g} {t}T: {x['pub']:.3f} of the published, {x['ctl']:.3f} of the control; limit {need}"
                )
    verdict = (
        "FAIL"
        if wrong
        else "NO_GAIN"
        if short
        else "PASS_WITH_REVIEW"
        if over
        else "PASS"
    )
    result = dict(
        verdict=verdict,
        wrong=wrong,
        short_of_gain=short,
        for_review=over,
        gains=gains,
        table=table,
    )
    (out / "verdict.json").write_text(json.dumps(result, indent=1))
    pct = lambda x: f"{(x - 1) * 100:+.0f}%"
    for r in table:
        ctl = f" ctl {r['ms']['ctl']:8.1f}" if "ctl" in r["ms"] else " " * 13
        print(
            f"{r['threads']}T {r['case']:42} pub {r['ms']['pub']:8.1f}{ctl} new {r['ms']['new']:8.1f} ms"
            f" {pct(r['ratio']['pub']):>5} cpu {pct(r['cpu_ratio']['pub']):>5}"
            f"  {r['peak_mb']['pub']:5.0f} -> {r['peak_mb']['new']:5.0f} MB  spread {r['spread']['pub']:.0%}/{r['spread']['new']:.0%}"
        )
    for g in gains:
        print(
            f"{g['threads']}T {g['group']:20} {pct(g['ratio']['pub']):>5} on the published, {pct(g['ratio']['ctl']):>5} on the control"
        )
    both = [r for r in table if "ctl" in r["ms"]]
    if both:
        x = gmean([r["ms"]["ctl"] / r["ms"]["pub"] for r in both])
        print(
            f"1.7.1 built here against the published: {pct(x)} over {len(both)} cells"
        )
    for title, x in (
        ("WRONG", wrong),
        ("SHORT OF THE GAIN", short),
        ("FOR REVIEW", over),
    ):
        for line in x:
            print(f"{title}: {line}")
    print(verdict)


p = argparse.ArgumentParser()
p.add_argument("mode", choices=("measure", "judge"))
p.add_argument("rest", nargs="*")
p.add_argument("--cpus", default="")
p.add_argument("--work", type=Path)
p.add_argument("--out", type=Path)
p.add_argument("--rounds", type=int, default=LIMITS["rounds"])
p.add_argument(
    "--threads",
    type=lambda s: [int(x) for x in s.split(",")],
    default=LIMITS["threads"],
)
p.add_argument("--only", nargs="*", default=[])
a = p.parse_args()
if a.mode == "measure":
    a.builds = a.rest
    measure(a)
else:
    judge(Path(a.rest[0]), a.rounds, a.threads, a.only)
