"""Ordered experiment: lock, materialize, forecast, measure, score, audit."""

import argparse
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from common import HERE, PRIOR, P, BARE, REC, VERSION, check, digest, read, run, write
from capture import distill
from corpus import SPLIT, cases, materialize
from disjoint import inventory
from evaluate import score
from merge.census import DRIVER as CENSUS
from pricing import MODEL, calibrate, previous
from projector import project
from uncertainty import bounds, pair

PARITY = BARE.with_name("full_parity")
FROZEN = HERE / "freeze.json"
OUT = HERE / "results"
MANIFEST = OUT / "manifest.json"
PRED = OUT / "predictions.json"
TIMES = OUT / "measured.json"
REPORT = OUT / "score.json"
MODELS = ("v23", "v24")
ROOT = HERE.parents[1]


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def committed(path):
    file = str(path.relative_to(ROOT))
    check(
        git("rev-parse", "HEAD:" + file) == git("hash-object", file),
        f"uncommitted evidence {file}",
    )


def hashes():
    files = [
        p
        for p in HERE.rglob("*")
        if p.is_file()
        and p != FROZEN
        and OUT not in p.parents
        and p.suffix in {".rs", ".py", ".json", ".gz"}
    ]
    files += [
        HERE / "protocol.md",
        HERE / "reconciliation.md",
        HERE / "methods.md",
        PRIOR.parent / "v2_2/stratified_sample.py",
        *PRIOR.glob("*.py"),
        PRIOR / "model.json",
        PRIOR / "labels.avsc",
        PRIOR / "split.json",
        PRIOR / "markers.c",
        *(PRIOR.parent / "distillate/recorder").glob("*.*"),
    ]
    return {str(f.relative_to(ROOT)): digest(f) for f in sorted(files)}


def binaries():
    return {p.name: digest(p) for p in (CENSUS, BARE, REC, PARITY)}


def freeze():
    check(not OUT.exists(), "already opened")
    check(calibrate() == read(MODEL), "prices")
    check(
        read(MODEL)["calibration_driver"] == digest(REC), "calibration build mismatch"
    )
    census_driver = digest(CENSUS)
    check(
        all(
            x["census"]["driver"] == census_driver
            for x in read(HERE / "receipts/ownership.json").values()
        ),
        "census build mismatch",
    )
    files = hashes()
    for k in files:
        committed(ROOT / k)
    write(
        FROZEN,
        dict(
            version=VERSION,
            parent=git("rev-parse", "HEAD"),
            files=files,
            binaries=binaries(),
            split=digest(HERE / "split.json"),
        ),
    )


def check_freeze(live=True):
    rec = read(FROZEN)
    check(
        rec["version"] == VERSION
        and rec["files"] == hashes()
        and rec["split"] == digest(HERE / "split.json"),
        "freeze drift",
    )
    committed(FROZEN)
    if live:
        check(rec["binaries"] == binaries(), "different driver")
    return rec


def prepare(data, public, old):
    check_freeze()
    forbidden, receipt = inventory(old)
    check(
        receipt == read(HERE / "receipts/exclusion.json"), "wrong exclusion inventory"
    )
    files = materialize(public, data, forbidden)
    OUT.mkdir(exist_ok=False)
    write(
        MANIFEST,
        dict(
            freeze=digest(FROZEN),
            exclusion=digest(HERE / "receipts/exclusion.json"),
            files=files,
        ),
    )


def sources(data=None):
    manifest = read(MANIFEST)
    check(
        manifest["freeze"] == digest(FROZEN)
        and manifest["exclusion"] == digest(HERE / "receipts/exclusion.json"),
        "source provenance",
    )
    files = manifest["files"]
    check(set(files) == {k for k, *_ in cases()}, "source roster")
    ids = {}
    for key, src, _, _ in cases():
        meta = files[key]
        check(
            meta["row_set"] == ids.setdefault(src, meta["row_set"]), "pair membership"
        )
        if data is not None:
            check(digest(data / meta["file"]) == meta["sha256"], "source changed")
    check(len(set(ids.values())) == len(ids), "duplicate source")
    return files


def tracepath(key):
    return OUT / "traces" / (key.replace("/", "-") + ".json")


def estimates(trace, book):
    # Give 2.3 its original two anchors even if a coverage failure
    # escalated 2.4 to a larger simulation.
    old = previous.project(dict(trace, samples=trace["samples"][:2]), book["baseline"])
    current = project(trace, book)
    current["bounds"] = bounds(current)
    return dict(v23=old, v24=current)


def actions(arms):
    pairs = {m: [] for m in MODELS}
    for mechanism, source, base, candidate in SPLIT["pairs"]:
        a, b = source + "/" + base, source + "/" + candidate
        for p in P:
            for m in MODELS:
                pairs[m].append(
                    dict(
                        mechanism=mechanism,
                        base=a,
                        candidate=b,
                        p=p,
                        **pair(arms[a][m], arms[b][m], p, legacy=m == "v23"),
                    )
                )
    return pairs


def forecasts(data=None):
    freeze = check_freeze(live=data is not None)
    files = sources(data)
    book = read(MODEL)
    arms = {}
    if data is not None:
        committed(MANIFEST)
        (OUT / "traces").mkdir(exist_ok=True)
    for key, _, _, spec in cases():
        path = tracepath(key)
        if data is not None and not path.exists():
            print("distill", key, flush=True)
            write(path, distill(spec, data / files[key]["file"]), compact=True)
        trace = read(path)
        check(
            trace["sha256"] == files[key]["sha256"]
            and trace["spec"] == spec
            and trace["rows"] == files[key]["rows"]
            and trace["driver"] == freeze["binaries"][REC.name]
            and trace["census"]["driver"] == freeze["binaries"][CENSUS.name],
            "trace identity",
        )
        arms[key] = dict(trace=digest(path), **estimates(trace, book))
    return dict(
        freeze=digest(FROZEN), manifest=digest(MANIFEST), arms=arms, pairs=actions(arms)
    )


def identity(obj, trace, spec):
    check(
        obj["rows"] == trace["rows"] and obj["bytes"] == trace["bytes"], "changed input"
    )
    fields = ["arrow_hash"] if spec[0] != "infer" else []
    if spec[0] != "pipe":
        fields.append("schema_hash")
        check(obj["schema_hash"] == trace["schema_hash"], "changed schema")
    return {k: obj[k] for k in fields}


def parity(spec, path, p, trace):
    a, b = [
        identity(run(spec, path, int(p), parity=True, binary=driver), trace, spec)
        for driver in (BARE, REC)
    ]
    result = dict(bare=a, recorder=b)
    if spec[0] != "infer":
        with TemporaryDirectory() as tmp:
            out = Path(tmp) / "column.ipc"
            legacy = identity(
                run(
                    spec,
                    path,
                    int(p),
                    parity=True,
                    binary=PARITY,
                    prefix=["env", f"CFAR_IPC={out}"],
                ),
                trace,
                spec,
            )
            check(out.stat().st_size > 0, "missing IPC")
            result.update(ipc=digest(out), ipc_legacy=legacy["arrow_hash"])
    return result


def sequence():
    roster = [(key, p) for key, *_ in cases() for p in P]
    return [roster if i % 2 == 0 else roster[::-1] for i in range(SPLIT["blocks"])]


def measure(data):
    check(not TIMES.exists() and not REPORT.exists(), "already measured")
    check_freeze()
    committed(PRED)
    for key, *_ in cases():
        committed(tracepath(key))
    check(forecasts() == read(PRED), "unreplayable forecasts")
    files = sources(data)
    inputs = {
        k: (spec, data / files[k]["file"], read(tracepath(k)))
        for k, _, _, spec in cases()
    }
    cells = {key: {p: dict(blocks_ms=[]) for p in P} for key in inputs}
    order = sequence()
    for i, block in enumerate(order):
        print("timing", i, flush=True)
        for key, p in block:
            spec, path, trace = inputs[key]
            obj = run(spec, path, int(p), runs=SPLIT["runs"], binary=BARE)
            identity(obj, trace, spec)
            cells[key][p]["blocks_ms"].append([1000 * x["wall"] for x in obj["runs"]])
    print("parity", flush=True)
    for key, p in order[0]:
        spec, path, trace = inputs[key]
        cells[key][p].update(parity(spec, path, p, trace))
    write(
        TIMES,
        dict(forecasts=digest(PRED), binaries=binaries(), order=order, cells=cells),
    )


def scores():
    f = read(PRED)
    obs = read(TIMES)
    check(
        obs["forecasts"] == digest(PRED)
        and obs["binaries"] == read(FROZEN)["binaries"]
        and obs["order"] == json.loads(json.dumps(sequence())),
        "measurement provenance",
    )
    for key, _, _, spec in cases():
        t = read(tracepath(key))
        for p in P:
            cell = obs["cells"][key][p]
            if spec[0] != "pipe":
                check(
                    all(
                        cell[source].get("schema_hash") == t["schema_hash"]
                        and t["schema_hash"]
                        for source in ("bare", "recorder")
                    ),
                    "absent or inconsistent schema",
                )
            if spec[0] != "infer":
                check(
                    all(cell.get(f) for f in ("ipc", "ipc_legacy")),
                    "missing IPC evidence",
                )
    return dict(
        predictions=digest(PRED),
        measurements=digest(TIMES),
        **{m: score(f, obs["cells"], m) for m in MODELS},
    )


def audit():
    check_freeze(False)
    check(calibrate() == read(MODEL), "unreplayable prices")
    check(forecasts() == read(PRED), "unreplayable forecasts")
    for key, *_ in cases():
        committed(tracepath(key))
    check(scores() == read(REPORT), "unreplayable score")
    chain = [read(FROZEN)["parent"]]
    for path in [FROZEN, MANIFEST, PRED, TIMES, REPORT]:
        committed(path)
        revs = git("log", "--format=%H", "--", str(path.relative_to(ROOT))).splitlines()
        check(len(revs) == 1, "rewritten evidence")
        rev = revs[0]
        check(
            rev != chain[-1] and git("merge-base", rev, chain[-1]) == chain[-1],
            "wrong order",
        )
        chain.append(rev)
    check(
        not git(
            "diff", "--name-only", "fa70da6", "--", ".", ":(exclude)research/v2_4/**"
        ),
        "historical drift",
    )
    subprocess.run(
        [sys.executable, PRIOR / "pipeline.py", "audit"],
        check=True,
        cwd=PRIOR,
        stdout=subprocess.DEVNULL,
    )
    return dict(history=chain, integrity=True, gates=read(REPORT)["v24"]["gates"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "step", choices=["freeze", "prepare", "predict", "measure", "score", "audit"]
    )
    for arg in ("data", "public", "old"):
        parser.add_argument("--" + arg, type=Path)
    args = parser.parse_args()
    if args.step in ("prepare", "predict", "measure"):
        check(args.data is not None, "--data required")
    if args.step == "prepare":
        prepare(args.data, args.public, args.old)
    elif args.step == "predict":
        write(PRED, forecasts(args.data))
    elif args.step == "measure":
        measure(args.data)
    elif args.step == "score":
        write(REPORT, scores())
    elif args.step == "audit":
        print(json.dumps(audit(), indent=2))
    else:
        freeze()
