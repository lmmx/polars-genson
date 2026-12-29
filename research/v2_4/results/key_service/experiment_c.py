"""Locked two-version comparison on split C. No tuning on A or B timings."""

import argparse
import fcntl
import json
import os
from pathlib import Path
from statistics import median
from unittest.mock import patch

from context_c import HERE, POST, VERSION, WITNESS, P, BARE, read, write, check, digest
from sources_c import SPLIT, EXCLUSIONS, cases, exclusions, materialize
import runner as previous
import experiment as primary
import scoreboard
import evaluate
from common import REC, run
from experiment import committed, git, ROOT, CENSUS
from projector_b import project as baseline, pair as old_pair
from service_c import MODEL, calibrate, distill, project, pair

LOCK = HERE / "freeze_c.json"
OUT = HERE / "validation"
MANIFEST = OUT / "manifest.json"
PRED = OUT / "predictions.json"
TIMES = OUT / "measured.json"
RESULT = OUT / "score.json"


def provenance():
    files = [
        p
        for p in HERE.glob("*")
        if p.is_file() and p != LOCK and p.suffix in (".py", ".json")
    ]
    files.extend(
        [
            previous.LOCK,
            previous.MANIFEST,
            HERE / "protocol.md",
            HERE / "methods.md",
            *(
                POST / s
                for s in (
                    "protocol.md",
                    "key_order.py",
                    "key_order.json",
                    "contrasts.json",
                    "residuals.py",
                )
            ),
        ]
    )
    return {str(p.relative_to(ROOT)): digest(p) for p in sorted(files)}


def binaries():
    return previous.binaries() | {WITNESS.name: digest(WITNESS)}


def freeze():
    check(not LOCK.exists() and not OUT.exists(), "already opened")
    previous.locked(True)
    check(calibrate() == read(MODEL), "new price mismatch")
    files = provenance()
    for name in files:
        committed(ROOT / name)
    write(
        LOCK,
        dict(
            version=VERSION,
            parent=git("rev-parse", "HEAD"),
            files=files,
            binaries=binaries(),
            software=previous.software(),
        ),
    )


def locked(live=False):
    previous.locked(live)
    committed(LOCK)
    record = read(LOCK)
    check(
        record["version"] == VERSION and record["files"] == provenance(),
        "changed source",
    )
    check(calibrate(record["binaries"][WITNESS.name]) == read(MODEL), "price replay")
    if live:
        check(
            record["binaries"] == binaries()
            and record["software"] == previous.software(),
            "different host",
        )
    return record


def prepare(folder, public, old, opened_a, opened_b):
    locked(True)
    check(not OUT.exists(), "spent")
    hashes, receipt = exclusions(old, opened_a, opened_b)
    check(receipt == read(EXCLUSIONS), "prior identity")
    files = materialize(public, folder, hashes)
    OUT.mkdir()
    write(MANIFEST, dict(lock=digest(LOCK), exclusions=digest(EXCLUSIONS), files=files))


def sources(folder=None):
    committed(MANIFEST)
    doc = read(MANIFEST)
    roster = doc["files"]
    check(
        doc["lock"] == digest(LOCK) and doc["exclusions"] == digest(EXCLUSIONS),
        "changed lock",
    )
    check(set(roster) == {k for k, *_ in cases()}, "source coverage")
    logical = {}
    for k, src, _, _ in cases():
        r = roster[k]
        check(
            logical.setdefault(src, r["logical"]) == r["logical"],
            "different logical input",
        )
        if folder:
            check(digest(folder / r["file"]) == r["sha256"], "changed payload")
    check(len(set(logical.values())) == len(logical), "duplicate source")
    return roster


def trace(key):
    return OUT / "traces" / (key.replace("/", "-") + ".json")


def actions(arms):
    results = {}
    for method, fn in [("v25", old_pair), ("v26", pair)]:
        rows = []
        for m, s, left, right in SPLIT["pairs"]:
            a, b = s + "/" + left, s + "/" + right
            for p in P:
                rows.append(
                    dict(
                        mechanism=m,
                        base=a,
                        candidate=b,
                        p=p,
                        **fn(arms[a][method], arms[b][method], p),
                    )
                )
        results[method] = rows
    return results


def forecasts(folder=None):
    record = locked(folder is not None)
    files = sources(folder)
    arms = {}
    sizes = {}
    if folder:
        (OUT / "traces").mkdir(exist_ok=True)
    for key, src, _, spec in cases():
        f = trace(key)
        meta = files[key]
        if folder and not f.exists():
            print("capture", key, flush=True)
            write(f, distill(spec, folder / meta["file"]), compact=True)
        d = read(f)
        t = d["prior"]["primary"]
        check(
            t["spec"] == spec
            and t["rows"] == meta["rows"]
            and t["sha256"] == meta["sha256"]
            and t["driver"] == record["binaries"][REC.name]
            and t["census"]["driver"] == record["binaries"][CENSUS.name],
            "identity",
        )
        check(
            sizes.setdefault(src, t["chunks"]) == t["chunks"], "different workload size"
        )
        base = baseline(d["prior"])
        candidate = project(d)
        check(
            all(
                v == candidate["stages"][stage]
                for stage, v in base["stages"].items()
                if stage != "rows"
            )
            and base["stages"]["rows"]["ir"] == candidate["stages"]["rows"]["ir"],
            "unexpected intervention",
        )
        arms[key] = dict(trace=digest(f), v25=base, v26=candidate)
    return dict(
        lock=digest(LOCK), manifest=digest(MANIFEST), arms=arms, pairs=actions(arms)
    )


def sequence():
    with patch.multiple(previous, cases=cases, SPLIT=SPLIT):
        return previous.sequence()


def measure(folder):
    locked(True)
    check(not TIMES.exists() and not RESULT.exists(), "already measured")
    committed(PRED)
    for k, *_ in cases():
        committed(trace(k))
    check(forecasts() == read(PRED), "prediction replay")
    files = sources(folder)
    inputs = {
        k: (spec, folder / files[k]["file"], read(trace(k))["prior"]["primary"])
        for k, _, _, spec in cases()
    }
    cells = {k: {p: dict(blocks_ms=[]) for p in P} for k in inputs}
    order = sequence()
    with Path(os.getenv("CFAR_LOCK", "/tmp/cfar24.lock")).open("a") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        for i, block in enumerate(order):
            print("block", i, flush=True)
            for k, p in block:
                spec, path, t = inputs[k]
                obj = run(spec, path, int(p), runs=SPLIT["runs"], binary=BARE)
                primary.identity(obj, t, spec)
                cells[k][p]["blocks_ms"].append([1000 * r["wall"] for r in obj["runs"]])
        print("schema parity", flush=True)
        for k, p in order[0]:
            spec, path, t = inputs[k]
            cells[k][p].update(primary.parity(spec, path, p, t))
    write(
        TIMES,
        dict(predictions=digest(PRED), order=order, binaries=binaries(), cells=cells),
        compact=True,
    )


def metrics(forecast, cells):
    with patch.multiple(scoreboard, cases=cases, SPLIT=SPLIT):
        scores = {m: scoreboard.single(forecast, cells, m) for m in ("v25", "v26")}
    check(
        scores["v25"]["observed"] == scores["v26"]["observed"], "different measurements"
    )

    for score in scores.values():
        score["paired_by_source"] = {
            group: evaluate.pairs(
                [
                    c
                    for c in score["cells"]
                    if (c["base"].split("/")[0] in SPLIT["blobs"])
                    == (group == "public")
                ]
            )
            for group in ("public", "generated")
        }

    def endpoints(r):
        arms = r["workloads"]
        wall = median(
            abs(arms[k]["error"]["wall" + p])
            for k, _, arm, _ in cases()
            if arm == "rotate"
            for p in P
        )
        return dict(
            all_pp=r["paired"]["all"]["delta_error_pp"]["median"],
            rotate_pp=r["paired"]["mechanisms"]["rotate"]["delta_error_pp"]["median"],
            rotate_wall=wall,
        )

    tests = {k: endpoints(v) for k, v in scores.items()}
    a, b = tests.values()
    improved = dict(
        all_pp=b["all_pp"] < a["all_pp"],
        rotate_pp=b["rotate_pp"] < a["rotate_pp"],
        rotate_wall=b["rotate_wall"] <= a["rotate_wall"],
    )
    return dict(
        **scores,
        tests=tests,
        improved=improved,
        promote=all(improved.values()) and all(scores["v26"]["gates"].values()),
    )


def scores():
    record = locked()
    committed(PRED)
    committed(TIMES)
    obs = read(TIMES)
    check(
        obs["binaries"] == record["binaries"]
        and obs["order"] == sequence()
        and obs["predictions"] == digest(PRED),
        "measurements",
    )
    f = forecasts()
    check(f == read(PRED), "forecasts changed")
    for k, *_ in cases():
        schema = read(trace(k))["prior"]["primary"]["schema_hash"]
        for c in obs["cells"][k].values():
            check(
                schema
                and c["bare"]["schema_hash"] == c["recorder"]["schema_hash"] == schema,
                "different implementation",
            )
    return dict(
        measurements=digest(TIMES), predictions=digest(PRED), **metrics(f, obs["cells"])
    )


def audit():
    report = read(RESULT)
    check(report == scores(), "different score")
    history = [read(LOCK)["parent"]]
    for f in (LOCK, MANIFEST, PRED, TIMES, RESULT):
        committed(f)
        (h,) = git("log", "--format=%H", "--", str(f.relative_to(ROOT))).splitlines()
        check(git("merge-base", h, history[-1]) == history[-1] != h, "order")
        history.append(h)
    for k, *_ in cases():
        f = trace(k)
        committed(f)
        check(
            git("rev-parse", history[3] + ":" + str(f.relative_to(ROOT)))
            == git("hash-object", str(f.relative_to(ROOT))),
            "late trace",
        )
    previous.audit()
    return dict(
        history=history,
        integrity=True,
        tests=report["improved"],
        gates=report["v26"]["gates"],
        promote=report["promote"],
    )


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument(
        "step", choices=("freeze", "prepare", "predict", "measure", "score", "audit")
    )
    for name in ("data", "public", "old", "opened_a", "opened_b"):
        cli.add_argument("--" + name, type=Path)
    args = cli.parse_args()
    if args.step in ("prepare", "predict", "measure"):
        check(args.data, "required data path")
    match args.step:
        case "freeze":
            freeze()
        case "prepare":
            prepare(args.data, args.public, args.old, args.opened_a, args.opened_b)
        case "predict":
            write(PRED, forecasts(args.data), compact=True)
        case "measure":
            measure(args.data)
        case "score":
            write(RESULT, scores())
        case "audit":
            print(json.dumps(audit(), indent=2))
