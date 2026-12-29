"""AA1 lifecycle. Freeze, collect sizing and clocks, seal budgets, confirm, audit."""

import argparse
import json
import platform
import subprocess
from pathlib import Path

import numpy as np
import scipy

from capture import binaries, capture, host, unpack
from design import (
    BASE,
    CONFIRM_N,
    CONTRACTS,
    HERE,
    HOLD,
    LIB,
    ROOT,
    SEEDS,
    VERSION,
    D,
    P,
    check,
    digest,
    inventory,
    key_of,
    plan_hash,
    read,
)
from precision import readout, summarize, summary_rows
from variance import analyze_nested

STUDY = str(HERE.relative_to(ROOT))
DEFAULT = HERE / "records"
RAW = {s: s + ".json.gz" for s in SEEDS}
LOCK = "freeze.json"
PLAN = "planning.json"
NESTED = "components.json"
SCORE = "confirmation.json"
STEPS = [
    [LOCK],
    [RAW["sizing"], RAW["nested"]],
    [PLAN, NESTED],
    [RAW["confirmation"]],
    [SCORE],
]


def git(*cmd):
    return subprocess.check_output(["git", *cmd], cwd=ROOT, text=True).strip()


def rel(file):
    return str(file.relative_to(ROOT))


def committed(file, ref="HEAD"):
    check(
        git("rev-parse", ref + ":" + rel(file)) == git("hash-object", file),
        f"uncommitted or stale {file.name}",
    )


def history(out, step):
    """The evidence at every step must have been committed before the next."""
    commits = []
    for block in STEPS[: step + 1]:
        common = set()
        for name in block:
            f = out / name
            committed(f)
            hashes = git(
                "log", "--format=%H", BASE + "..HEAD", "--", rel(f)
            ).splitlines()
            check(len(hashes) == 1, "modified record")
            common.update(hashes)
        check(len(common) == 1, "stage split across commits")
        current = common.pop()
        previous = commits[-1] if commits else read(out / LOCK)["parent"]
        check(
            current != previous and git("merge-base", previous, current) == previous,
            "out of sequence",
        )
        commits.append(current)
    return commits


def version():
    return {
        "python": platform.python_version(),
        "numpy": np.__version__,
        "scipy": scipy.__version__,
    }


def source_files():
    return sorted(
        [p for p in HERE.iterdir() if p.is_file() and p.suffix in (".py", ".rs")]
        + [
            HERE / "protocol.md",
            D / "manifest.json",
            D / "score.json",
            HERE.parents[1] / "schedule" / "build_probe.py",
            HERE.parents[1] / "schedule" / "events.rs",
            HERE.parents[1] / "schedule" / "account.py",
            HERE.parents[2] / "v2_3" / "build.py",
            HERE.parents[2] / "distillate" / "recorder" / "patch.py",
            HERE.parents[2] / "distillate" / "recorder" / "distill_driver.rs",
        ]
    )


def fixed():
    return {
        "version": VERSION,
        "base": BASE,
        "core": LIB,
        "old_research_tree": git("rev-parse", BASE + ":research"),
        "sources": {rel(f): digest(f) for f in source_files()},
        "inputs": inventory(),
        "schedules": {s: plan_hash(s) for s in SEEDS},
    }


def normalized(obj):
    # Avoid platform-specific final bits in text. Decisions use unrounded values.
    if isinstance(obj, dict):
        return {k: normalized(v) for k, v in obj.items()}
    if isinstance(obj, (list, tuple)):
        return [normalized(v) for v in obj]
    if isinstance(obj, (float, np.floating)):
        return float(f"{obj:.11g}")
    return obj


def write(out, obj):
    with out.open("x") as f:
        json.dump(normalized(obj), f, indent=2, sort_keys=True, allow_nan=False)
        f.write("\n")


def unchanged():
    check(git("merge-base", BASE, "HEAD") == BASE, "wrong predecessor")
    check(
        git("diff", "--name-only", BASE, "--", ".", f":(exclude){STUDY}/**") == "",
        "outside AA1 changed",
    )


def freeze(out):
    unchanged()
    for f in source_files():
        committed(f)
    state = {
        **fixed(),
        "parent": git("rev-parse", "HEAD"),
        "software": version(),
        "rustc": subprocess.check_output(["rustc", "-Vv"], text=True),
        "host": host(),
        "binaries": binaries(),
    }
    out.mkdir(exist_ok=False, parents=True)
    write(out / LOCK, state)


def locked(out, live=False):
    doc = read(out / LOCK)
    check(all(doc[k] == v for k, v in fixed().items()), "study drift")
    if out == DEFAULT:
        unchanged()
        for f in source_files():
            committed(f, doc["parent"])
    check(version() == doc["software"], "use the recorded analysis environment")
    if live:
        check(
            binaries() == doc["binaries"] and host() == doc["host"], "runtime changed"
        )
    return doc


def binding(out, phase):
    return {
        name: digest(out / name)
        for name in ([LOCK, PLAN, NESTED] if phase == "confirmation" else [LOCK])
    }


def extract(out, phase, doc):
    records, begin, end = unpack(out / RAW[phase], phase, binding(out, phase), doc)
    counts = {
        "raw": digest(out / RAW[phase]),
        "binding": binding(out, phase),
        "start_utc_ns": begin["utc_ns"],
        "end_utc_ns": end["utc_ns"],
        "elapsed_s": (end["monotonic_ns"] - begin["monotonic_ns"]) / 1e9,
        "processes": len(records),
        "pools": sum(len(p) for _, p in records),
        "calls": sum(len(c) for _, pools in records for _, c, _ in pools),
        "marked_tasks": sum(
            len(c) * 4 * job[1] for job, pools in records if job[5] for _, c, _ in pools
        ),
    }
    return records, counts


def planning(out, doc):
    groups, counts = extract(out, "sizing", doc)
    plan = {"evidence": counts, "contracts": summarize(groups, "sizing")}
    groups, counts = extract(out, "nested", doc)
    check(counts["start_utc_ns"] > plan["evidence"]["end_utc_ns"], "diagnostic order")
    components = {
        "evidence": counts,
        "contracts": analyze_nested(groups, doc["inputs"]),
    }
    return plan, components


def verification(out, doc):
    groups, counts = extract(out, "confirmation", doc)
    earlier = read(out / NESTED)
    check(counts["start_utc_ns"] > earlier["evidence"]["end_utc_ns"], "phase overlap")
    sizing = read(out / PLAN)["contracts"]
    result = summarize(groups, "confirmation")
    for k, m in enumerate(CONTRACTS):
        n = max(sizing[m]["max_n"].values())
        forecast = {
            "n": n,
            "per_arm_calls": n * 8,
            "processes": n * (2 if m == "fresh" else 1),
        }
        if n <= CONFIRM_N:
            # A prespecified secondary check. It cannot alter the 64-unit verdict.
            prefix = {}
            for i, name in enumerate(HOLD):
                for p in P:
                    values, *_ = summary_rows(groups, name, p, m, CONFIRM_N)
                    item = readout(values[:n], m, 591090 + k * 100 + i * 10 + p)
                    prefix[key_of(name, p)] = {
                        field: item[field]
                        for field in ("family_95", "pct", "gates", "adequate")
                    }
            forecast["prefix"] = prefix
        result[m]["sizing_max"] = forecast
    return {"evidence": counts, "contracts": result}


def audit(out):
    doc = locked(out)
    commits = history(out, 4) if out == DEFAULT else []
    plan, components = planning(out, doc)
    check(normalized(plan) == read(out / PLAN), "sizing mismatch")
    check(normalized(components) == read(out / NESTED), "nested mismatch")
    final = verification(out, doc)
    check(normalized(final) == read(out / SCORE), "verification mismatch")
    print(
        json.dumps(
            {
                "integrity": True,
                "chronology": commits,
                "verdict": {
                    m: c["precision_verdict"] for m, c in final["contracts"].items()
                },
                "totals": {
                    k: sum(r["evidence"][k] for r in (plan, components, final))
                    for k in ("processes", "pools", "calls", "marked_tasks")
                },
            },
            indent=2,
        )
    )


def execute(step, out, data):
    if step == "freeze":
        freeze(out)
        return
    if step == "audit":
        audit(out)
        return
    doc = locked(out, step in ("size", "confirm"))
    if out == DEFAULT:
        history(out, {"size": 0, "plan": 1, "confirm": 2, "score": 3}[step])
    if step == "size":
        for name in ("sizing", "nested"):
            capture(name, data, out / RAW[name], binding(out, name))
    elif step == "plan":
        check(not (out / RAW["confirmation"]).exists(), "confirmation started")
        plan, comp = planning(out, doc)
        write(out / PLAN, plan)
        write(out / NESTED, comp)
    elif step == "confirm":
        plan, comp = planning(out, doc)
        check(
            normalized(plan) == read(out / PLAN)
            and normalized(comp) == read(out / NESTED),
            "budget not sealed",
        )
        capture(
            "confirmation",
            data,
            out / RAW["confirmation"],
            binding(out, "confirmation"),
        )
    else:
        write(out / SCORE, verification(out, doc))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "step",
        choices=["freeze", "size", "plan", "confirm", "score", "audit", "replicate"],
    )
    parser.add_argument("--data", type=Path)
    parser.add_argument("--out", type=Path)
    a = parser.parse_args()
    if a.step in ("size", "confirm", "replicate") and a.data is None:
        parser.error("--data is required")
    if a.step == "replicate" and not a.out:
        parser.error("use --out with a fresh directory outside the repository")
    if a.out and (
        a.step not in ("audit", "replicate") or a.out.resolve().is_relative_to(ROOT)
    ):
        parser.error("use external records only for audit or replication")
    out = a.out.resolve() if a.out else DEFAULT
    steps = (
        ["freeze", "size", "plan", "confirm", "score", "audit"]
        if a.step == "replicate"
        else [a.step]
    )
    for step in steps:
        execute(step, out, a.data)


if __name__ == "__main__":
    main()
