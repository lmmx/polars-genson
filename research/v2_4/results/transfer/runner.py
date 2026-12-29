"""Ordered 2.5.0 experiment with an independently replayable freeze and score."""

import argparse
import fcntl
import json
import os
from pathlib import Path
import platform
from tempfile import TemporaryDirectory

import polars as pl
import pyarrow

from shared import P, HERE, BASE, VERSION, LOCAL, BARE, check, digest, read, write
import experiment as prior
from common import REC, run
from book import calibrate, MODEL, CONTROL_CHECK
from build_reader import INTERVENTION
from build_boundary import BOUNDARY
from corpus_b import SPLIT, cases, materialize
from evidence import distill, augment, load_strings
from exclusion import exclusions, PROVENANCE
from projector_b import project
from scoreboard import actions, evaluate_all
from capture import observe, simulate
from trace_work import materialize as slice_file
from merge.census import DRIVER
from experiment import ROOT, git, committed

LOCK = HERE / "freeze_b.json"
OUT = HERE / "validation"
MANIFEST = OUT / "manifest.json"
PRED = OUT / "predictions.json"
TIMES = OUT / "measured.json"
RESULT = OUT / "score.json"


def files():
    dependencies = [
        BASE / "freeze.json",
        prior.MANIFEST,
        BASE.parent / "v2_2/create_and_freeze_split.py",
        ROOT / "bench/claims_rows.py",
        ROOT / "bench/data/claims.parquet",
        *(ROOT / "genson-cli/tests/data/claims").glob("x1818_L*.jsonl"),
    ]
    sources = [
        p
        for p in HERE.rglob("*")
        if p.is_file()
        and p != LOCK
        and OUT not in p.parents
        and p.suffix in (".py", ".rs", ".json", ".gz")
    ] + [HERE / "design.md", HERE / "methods.md"]
    return {str(f.relative_to(ROOT)): digest(f) for f in sorted(dependencies + sources)}


def binaries():
    return prior.binaries() | {
        p.name: digest(p) for p in (LOCAL, INTERVENTION, BOUNDARY)
    }


def software():
    return dict(
        python=platform.python_version(),
        polars=pl.__version__,
        pyarrow=pyarrow.__version__,
        cpu=next(
            x.split(": ")[-1].strip()
            for x in Path("/proc/cpuinfo").read_text().splitlines()
            if x.startswith("model name")
        ),
    )


def prices():
    b, c = calibrate()
    check(b == read(MODEL) and c == read(CONTROL_CHECK), "control replay")
    return b


def freeze():
    check(not OUT.exists() and not LOCK.exists(), "already opened")
    prior.check_freeze()
    b = prices()
    check(
        b["local"] == digest(LOCAL)
        and digest(BOUNDARY) == read(HERE / "ordered.json")["driver"]
        and digest(INTERVENTION) == read(HERE / "intervention.json")["driver"],
        "control driver mismatch",
    )
    hashes = files()
    for file in hashes:
        committed(ROOT / file)
    write(
        LOCK,
        dict(
            version=VERSION,
            parent=git("rev-parse", "HEAD"),
            sources=hashes,
            binaries=binaries(),
            software=software(),
        ),
    )


def locked(live=False):
    prior.check_freeze(live)
    committed(LOCK)
    v = read(LOCK)
    check(v["version"] == VERSION and v["sources"] == files(), "source drift")
    if live:
        check(
            v["binaries"] == binaries() and v["software"] == software(),
            "changed experiment",
        )
    return v


def prepare(data, repo, old, opened):
    locked(True)
    check(not OUT.exists(), "already opened")
    ids, evidence = exclusions(old, opened)
    check(evidence == read(PROVENANCE), "exclusion drift")
    roster = materialize(repo, data, ids)
    OUT.mkdir(exist_ok=False)
    write(MANIFEST, dict(lock=digest(LOCK), exclusion=digest(PROVENANCE), files=roster))


def sources(folder=None):
    doc = read(MANIFEST)
    check(
        doc["lock"] == digest(LOCK) and doc["exclusion"] == digest(PROVENANCE),
        "manifest ancestry",
    )
    roster = doc["files"]
    check(set(roster) == {key for key, *_ in cases()}, "wrong arm roster")
    contents = {}
    for name, src, variant, _ in cases():
        r = roster[name]
        check(
            r["logical"] == contents.setdefault(src, r["logical"]),
            "different logical rows",
        )
        if variant not in ("rotate", "reverse", "cluster"):
            base = roster[src + "/" + SPLIT["workloads"][src][0]]
            check(r["ordered"] == base["ordered"], "different record order")
        if folder:
            check(r["sha256"] == digest(folder / r["file"]), "different files")
    check(len(set(contents.values())) == len(contents), "shared logical source")
    return roster


def tracefile(key):
    return OUT / "traces" / (key.replace("/", "-") + ".json")


def layout_arm(spec, path, earlier):
    # Known-label physical variants have byte-identical ordered rows.
    # One ladder suffices. Reconstruct both indices and source digests.
    check(spec == earlier["spec"] and spec[0] == "pipe", "different consumer")
    rows = load_strings(path, spec)
    with TemporaryDirectory() as tmp:
        for anchor in earlier["samples"]:
            _, info = slice_file(rows, anchor["rows"], spec, Path(tmp))
            check(all(info[k] == anchor[k] for k in info), "different ladder")
    evidence = observe(
        spec,
        path,
        dict(
            rows=len(rows),
            bytes=sum(len(x.encode()) for x in rows),
            sha256=digest(path),
        ),
        False,
    )
    data = earlier | evidence | dict(read_ir=simulate(spec, path, read_only=True))
    return augment(data, path)


def forecasts(data=None):
    lock = locked(data is not None)
    committed(MANIFEST)
    roster = sources(data)
    primary = read(prior.MODEL)
    b = prices()
    if data:
        (OUT / "traces").mkdir(exist_ok=True)
    arms = {}
    reuse = {}
    for key, src, _, spec in cases():
        path = tracefile(key)
        meta = roster[key]
        cache = (src, tuple(spec), meta["ordered"])
        if data and not path.exists():
            print("capture", key, flush=True)
            raw = data / meta["file"]
            d = (
                layout_arm(spec, raw, reuse[cache])
                if cache in reuse
                else distill(spec, raw)
            )
            write(path, d, compact=True)
        d = read(path)
        t = d["primary"]
        check(
            t["sha256"] == meta["sha256"]
            and t["rows"] == meta["rows"]
            and t["spec"] == spec
            and t["driver"] == lock["binaries"][REC.name]
            and t["census"]["driver"] == lock["binaries"][DRIVER.name],
            "different trace",
        )
        if spec[0] == "pipe":
            check(
                t["samples"] == reuse.setdefault(cache, t)["samples"],
                "different slice coverage",
            )
        estimates = prior.estimates(t, primary)
        arms[key] = dict(trace=digest(path), **estimates, v25=project(d, b))
    return dict(
        lock=digest(LOCK), manifest=digest(MANIFEST), arms=arms, pairs=actions(arms)
    )


def sequence():
    rows = [[k, p] for k, *_ in cases() for p in P]
    return [rows if i % 2 == 0 else rows[::-1] for i in range(SPLIT["blocks"])]


def measure(data):
    check(not TIMES.exists() and not RESULT.exists(), "already measured")
    locked(True)
    committed(PRED)
    for key, *_ in cases():
        committed(tracefile(key))
    check(forecasts() == read(PRED), "changed forecasts")
    roster = sources(data)
    inputs = {
        k: (s, data / roster[k]["file"], read(tracefile(k))["primary"])
        for k, _, _, s in cases()
    }
    cells = {k: {p: dict(blocks_ms=[]) for p in P} for k in inputs}
    order = sequence()
    with Path(os.getenv("CFAR_LOCK", "/tmp/cfar24.lock")).open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for i, block in enumerate(order):
            print("block", i, flush=True)
            for k, p in block:
                spec, path, t = inputs[k]
                obj = run(spec, path, int(p), runs=SPLIT["runs"], binary=BARE)
                prior.identity(obj, t, spec)
                cells[k][p]["blocks_ms"].append([1000 * x["wall"] for x in obj["runs"]])
        print("separate parity checks", flush=True)
        for k, p in order[0]:
            spec, path, t = inputs[k]
            cells[k][p].update(prior.parity(spec, path, p, t))
    write(
        TIMES,
        dict(predictions=digest(PRED), order=order, binaries=binaries(), cells=cells),
        compact=True,
    )


def scores():
    lock = locked()
    committed(PRED)
    committed(TIMES)
    obs = read(TIMES)
    check(
        obs["predictions"] == digest(PRED)
        and obs["binaries"] == lock["binaries"]
        and obs["order"] == sequence(),
        "wrong measurements",
    )
    check(forecasts() == read(PRED), "forecast replay")
    for key, _, _, spec in cases():
        trace = read(tracefile(key))["primary"]
        for p in P:
            cell = obs["cells"][key][p]
            if spec[0] != "pipe":
                check(
                    trace["schema_hash"]
                    and all(
                        cell[k]["schema_hash"] == trace["schema_hash"]
                        for k in ("recorder", "bare")
                    ),
                    "schema drift",
                )
            if spec[0] != "infer":
                check(cell.get("ipc") and cell.get("ipc_legacy"), "missing parity")
    return dict(
        predictions=digest(PRED),
        measurements=digest(TIMES),
        **evaluate_all(read(PRED), obs["cells"]),
    )


def audit():
    decision = read(RESULT)
    check(scores() == decision, "score replay")
    history = [read(LOCK)["parent"]]
    for path in (LOCK, MANIFEST, PRED, TIMES, RESULT):
        committed(path)
        revisions = git(
            "log", "--format=%H", "--", str(path.relative_to(ROOT))
        ).splitlines()
        check(len(revisions) == 1, "rewritten evidence")
        h = revisions[0]
        check(
            history[-1] != h and git("merge-base", h, history[-1]) == history[-1],
            "experiment order",
        )
        history.append(h)
    for key, *_ in cases():
        f = tracefile(key)
        committed(f)
        check(
            git("rev-parse", history[3] + ":" + str(f.relative_to(ROOT)))
            == git("hash-object", str(f.relative_to(ROOT))),
            "late trace change",
        )
    prior.audit()
    return dict(
        integrity=True,
        history=history,
        gates=decision["v25"]["gates"],
        improvement=decision["test"]["improvement"],
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "step", choices=["freeze", "prepare", "predict", "measure", "score", "audit"]
    )
    for name in ("data", "repo", "old", "opened"):
        parser.add_argument("--" + name, type=Path)
    args = parser.parse_args()
    if args.step in {"prepare", "predict", "measure"}:
        check(args.data, "missing data path")
    match args.step:
        case "freeze":
            freeze()
        case "prepare":
            prepare(args.data, args.repo, args.old, args.opened)
        case "predict":
            write(PRED, forecasts(args.data), compact=True)
        case "measure":
            measure(args.data)
        case "score":
            write(RESULT, scores())
        case "audit":
            print(json.dumps(audit(), indent=2))
