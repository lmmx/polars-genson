"""Blind schedule-only study, sharing the exact C sweep and B evaluation."""

import argparse
import json
from pathlib import Path
from unittest.mock import patch

from context_d import (
    HERE,
    PRICE,
    RAW,
    SCAN,
    VERSION,
    P,
    check,
    digest,
    read,
    tables,
    write,
)

# isort: split
from avoid_seen import RECEIPT, excluded
from population_d import SPLIT, cases, materialize
from row_cost import SCAN_PRICE, baseline, distill, pair, project

# isort: split
import evaluate
import experiment_c as c
import scoreboard
import transfer_test
from acquisition import EXE
from experiment import CENSUS, REC, ROOT, committed, git
from placebo import load
from projector_b import pair as prior_pair

# Stable references while the shared sweep uses split D's output paths.
prior_lock = c.locked
PRIOR_RESULT = c.RESULT
LOCK = HERE / "freeze_d.json"
OUT = HERE / "validation"
MANIFEST = OUT / "manifest.json"
PRED = OUT / "predictions.json"
TIMES = OUT / "measured.json"
RESULT = OUT / "score.json"
METHODS = ("v25", "duration", "v27")


def provenance():
    files = [
        p
        for p in HERE.iterdir()
        if p.is_file() and p != LOCK and p.suffix in (".py", ".json")
    ]
    files.extend(
        p
        for folder in (SCAN, HERE.parent / "noise")
        for p in folder.iterdir()
        if p.is_file() and p.suffix in (".py", ".rs", ".json", ".gz", ".md")
    )
    files.extend(
        [c.LOCK, c.MANIFEST, PRIOR_RESULT, HERE / "protocol.md", HERE / "methods.md"]
    )
    return {str(p.relative_to(ROOT)): digest(p) for p in sorted(files)}


def calibration():
    book = tables(load(RAW))
    check(
        book == read(PRICE)
        and digest(PRICE) == SCAN_PRICE
        and all(book["increased"].values()),
        "invalid scan controls",
    )
    return book


def control_binaries(live=False):
    recorded = {
        EXE.name: load(RAW)["probe"],
        transfer_test.PROBE.name: load(transfer_test.ROWS)["probe"],
    }
    if live:
        check(
            recorded == {p.name: digest(p) for p in (EXE, transfer_test.PROBE)},
            "clock or scanner changed",
        )
    return recorded


def freeze():
    check(not LOCK.exists() and not OUT.exists(), "spent")
    prior_lock(True)
    book = calibration()
    transfer = transfer_test.score(load(transfer_test.ROWS), book)
    check(
        transfer == read(transfer_test.SCORE) and transfer["warrants_trial"],
        "unqualified mechanism",
    )
    files = provenance()
    for path in files:
        committed(ROOT / path)
    write(
        LOCK,
        {
            "version": VERSION,
            "parent": git("rev-parse", "HEAD"),
            "files": files,
            "binaries": c.binaries(),
            "control_binaries": control_binaries(True),
            "software": c.previous.software(),
        },
    )


def locked(live=False):
    prior_lock(live)
    committed(LOCK)
    record = read(LOCK)
    check(
        record["version"] == VERSION
        and record["files"] == provenance()
        and record["control_binaries"] == control_binaries(live),
        "D source drift",
    )
    calibration()
    if live:
        check(
            record["binaries"] == c.binaries()
            and record["software"] == c.previous.software(),
            "environment",
        )
    return record


def prepare(a):
    locked(True)
    check(not OUT.exists(), "opened")
    ids, receipt = excluded(a.old, a.opened_a, a.opened_b, a.opened_c)
    check(receipt == read(RECEIPT), "exclusions")
    roster = materialize(a.vega, a.sea, a.data, ids)
    OUT.mkdir()
    write(
        MANIFEST, {"lock": digest(LOCK), "exclusions": digest(RECEIPT), "files": roster}
    )


def sources(folder=None):
    committed(MANIFEST)
    doc = read(MANIFEST)
    check(
        doc["lock"] == digest(LOCK) and doc["exclusions"] == digest(RECEIPT),
        "source lock",
    )
    files = doc["files"]
    check(set(files) == {k for k, *_ in cases()}, "different cases")
    logical = {}
    physical = set()
    for k, src, arm, _ in cases():
        rec = files[k]
        check(
            logical.setdefault(src, (rec["rows"], rec["logical"]))
            == (rec["rows"], rec["logical"])
            and rec["file"] == f"{src}-{arm}.parquet"
            and rec["ordered"] not in physical,
            "duplicate or mismatched input",
        )
        physical.add(rec["ordered"])
        if folder:
            check(rec["sha256"] == digest(folder / rec["file"]), "different file")
    check(
        len({v for _, v in logical.values()}) == len(logical),
        "different sources required",
    )
    return files


def trace(k):
    return OUT / "traces" / (k.replace("/", "-") + ".json")


def actions(arms):
    results = {}
    for model in METHODS:
        fn = prior_pair if model == "v25" else pair
        rows = []
        for m, s, left, right in SPLIT["pairs"]:
            a, b = s + "/" + left, s + "/" + right
            for p in P:
                rows.append(
                    {
                        "mechanism": m,
                        "base": a,
                        "candidate": b,
                        "p": p,
                        **fn(arms[a][model], arms[b][model], p),
                    }
                )
        results[model] = rows
    return results


def validate_change(base, other):
    for k, stage in base["stages"].items():
        after = other["stages"][k]
        if k != "rows" or not other["row_schedule"]["replaced"]:
            check(stage == after, "changed unrelated work")
            continue
        check(
            set(stage) == set(after)
            and all(stage[x] == after[x] for x in stage if x not in ("ns", "detail")),
            "changed service",
        )
        for p in P:
            f, g = stage["detail"][p], after["detail"][p]
            if p == "4":
                check(
                    all(
                        f[x] == g[x]
                        for x in (
                            "tasks",
                            "groups",
                            "service_ns",
                            "ideal_ns",
                            "lower_ns",
                            "topology",
                        )
                    ),
                    "changed fork demand",
                )
            else:
                check(f == g, "changed another pool")
    check(
        all(base["ms"][p] == other["ms"][p] for p in P[:2])
        and all(
            base["bounds"][k] == other["bounds"][k]
            for k in ("wall1", "wall2", "scale2")
        ),
        "changed 1/2T",
    )


def forecasts(folder=None):
    record = locked(folder is not None)
    files = sources(folder)
    arms = {}
    if folder:
        (OUT / "traces").mkdir(exist_ok=True)
    for k, _, _, spec in cases():
        meta = files[k]
        f = trace(k)
        if folder and not f.exists():
            print("capture", k, flush=True)
            write(f, distill(spec, folder / meta["file"]), compact=True)
        d = read(f)
        t = d["prior"]["primary"]
        check(
            t["spec"] == spec
            and all(t[x] == meta[x] for x in ("rows", "bytes", "sha256"))
            and t["driver"] == record["binaries"][REC.name]
            and t["census"]["driver"] == record["binaries"][CENSUS.name],
            "record identity",
        )
        values = {
            "v25": baseline(d["prior"]),
            "v27": project(d),
            "duration": project(d, "duration"),
        }
        for method in ("v27", "duration"):
            validate_change(values["v25"], values[method])
        arms[k] = {"trace": digest(f), **values}
    return {
        "lock": digest(LOCK),
        "manifest": digest(MANIFEST),
        "arms": arms,
        "pairs": actions(arms),
    }


def sequence():
    with patch.multiple(c.previous, cases=cases, SPLIT=SPLIT):
        return c.previous.sequence()


def metrics(forecast, cells):
    with patch.multiple(scoreboard, cases=cases, SPLIT=SPLIT):
        summaries = {m: scoreboard.single(forecast, cells, m) for m in METHODS}
    for method, s in summaries.items():
        check(s["observed"] == summaries["v25"]["observed"], "different timing input")
        s["paired_by_source"] = {
            group: evaluate.pairs(
                [
                    r
                    for r in s["cells"]
                    if (r["base"].split("/")[0] in SPLIT["blobs"])
                    == (group == "public")
                ]
            )
            for group in ("public", "generated")
        }
        s["replaced"] = [
            k
            for k, a in forecast["arms"].items()
            if method != "v25" and a[method]["row_schedule"]["replaced"]
        ]
    a, b, x = [summaries[k]["overall"] for k in METHODS]
    tests = {
        "wall4": x["wall4"]["median"] < a["wall4"]["median"],
        "scale4": x["scale4"]["median"] < a["scale4"]["median"],
        "vs_duration_scale4": x["scale4"]["median"] < b["scale4"]["median"],
    }
    return {
        **summaries,
        "improved": tests,
        "promote": all(tests.values()) and all(summaries["v27"]["gates"].values()),
    }


def inherited_io():
    # Use the same nested primary structure, validation logic and exact BARE
    # invocation as C, replacing only the roster, paths and prediction methods.
    return patch.multiple(
        c,
        locked=locked,
        sources=sources,
        trace=trace,
        cases=cases,
        SPLIT=SPLIT,
        sequence=sequence,
        forecasts=forecasts,
        metrics=metrics,
        PRED=PRED,
        TIMES=TIMES,
        RESULT=RESULT,
    )


def measure(folder):
    with inherited_io():
        c.measure(folder)


def scores():
    with inherited_io():
        return c.scores()


def audit():
    report = read(RESULT)
    check(report == scores(), "score changed")
    history = [read(LOCK)["parent"]]
    for f in (LOCK, MANIFEST, PRED, TIMES, RESULT):
        committed(f)
        (h,) = git("log", "--format=%H", "--", str(f.relative_to(ROOT))).splitlines()
        check(git("merge-base", h, history[-1]) == history[-1] != h, "stage order")
        history.append(h)
    for k, *_ in cases():
        f = trace(k)
        committed(f)
        check(
            git("rev-parse", history[3] + ":" + str(f.relative_to(ROOT)))
            == git("hash-object", str(f.relative_to(ROOT))),
            "late trace",
        )
    for name, sha in read(LOCK)["files"].items():
        check(
            git("rev-parse", history[0] + ":" + name) == git("hash-object", name)
            and digest(ROOT / name) == sha,
            "post-lock inputs",
        )
    check(
        transfer_test.score(load(transfer_test.ROWS), calibration())
        == read(transfer_test.SCORE),
        "parser controls",
    )
    c.audit()
    return {
        "history": history,
        "integrity": True,
        "tests": report["improved"],
        "gates": report["v27"]["gates"],
        "promote": report["promote"],
    }


if __name__ == "__main__":
    cli = argparse.ArgumentParser()
    cli.add_argument(
        "step", choices=("freeze", "prepare", "predict", "measure", "score", "audit")
    )
    for arg in ("data", "vega", "sea", "old", "opened_a", "opened_b", "opened_c"):
        cli.add_argument("--" + arg, type=Path)
    args = cli.parse_args()
    if args.step in ("prepare", "predict", "measure"):
        check(args.data, "required input root")
    match args.step:
        case "freeze":
            freeze()
        case "prepare":
            prepare(args)
        case "predict":
            write(PRED, forecasts(args.data), compact=True)
        case "measure":
            measure(args.data)
        case "score":
            write(RESULT, scores())
        case "audit":
            print(json.dumps(audit(), indent=2))
