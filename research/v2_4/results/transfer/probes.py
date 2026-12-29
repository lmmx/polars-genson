"""Primitive controls. Each timing is a new process on the same pinned driver."""

from pathlib import Path
import json
import random
from tempfile import TemporaryDirectory
from shared import HERE, P, LOCAL, check, digest, read, write
from common import REC
from capture import simulate
from inventory import expected, verify, witness
from merge.census import census

PRICES = HERE / "controls"
FLAT = ["infer", "item", "default_ndjson"]
KNOWN = ["pipe", "labels", "map_labels_pipe", "labels.avsc"]


def profiles(spec, path, sim):
    sched = {}
    samples = {}
    for p in P:
        samples[p] = []
        for _ in range(7):
            top, obs = witness(spec, path, int(p), runs=6, calibration=True)
            check(top == sched.setdefault(p, top), "routing drift")
            samples[p].append(
                dict(stages=obs["stages"], window=obs["window"], glue=obs["glue"])
            )
    record = dict(**sim, sched=sched, inventory=expected(spec, sim["rows"])[2])
    verify(spec, record, calibration=True)
    return dict(
        **record, native=samples, driver=digest(REC), spec=spec, sha256=digest(path)
    )


def vectors(w, label, n=2048):
    # Changing schema reuse while keeping key ids fixed. Every four consecutive
    # masks have identical totals for all types, byte sizes and text. The first
    # component selects the phase, so all masks up to 4**4 are distinct.
    types = [1000, True, None, "lo"]
    keys = [f"rpath_{k:03}" for k in range(w)]
    for i in range(n):
        masks = {
            "stable": 1,
            "lookup": 4,
            "alt": 64,
            "build": 256,
            "repeat": 64,
            "permute": 64,
            "switch": 64,
        }
        variant = (i // 8) % 64 if label == "repeat" else i % masks[label]
        phase, pattern = variant % 4, variant // 4
        shift = i % 2 * (w // 2) if label == "permute" else 0
        # 'switch' rotates disjoint key sets. 'permute' preserves the vocabulary.
        if label == "switch":
            rowkeys = [f"rpath_{k + i % 2 * w:03}" for k in range(w)]
        else:
            rowkeys = keys[shift:] + keys[:shift]
        row = {
            k: types[
                (phase + j + (0 if not j else (pattern // 4 ** ((j - 1) % 3)) % 4)) % 4
            ]
            for j, k in enumerate(rowkeys)
        }
        yield json.dumps(row, separators=(",", ":"))


def streams(w, label, n):
    rng = random.Random(2022173 + w)
    for i in range(n):
        row = {}
        for j in range(w):
            key = f"stream_{j:02}"
            val = (
                f"p{rng.getrandbits(60):015x}"
                if label == "text"
                else rng.uniform(-20, 50)
                if label == "real"
                else rng.randrange(100000)
            )
            row[key] = val
        yield json.dumps(row, separators=(",", ":"))


def row_cases():
    for w in (4, 24, 12):
        for label in (
            "stable",
            "lookup",
            "alt",
            "build",
            "repeat",
            "permute",
            "switch",
        ):
            yield f"path-{w}-{label}", list(vectors(w, label))
    for w, n in ((6, 4096), (16, 1024), (9, 2048)):
        for label in ("text", "real", "int"):
            yield f"stream-{w}-{label}", list(streams(w, label, n))


def row_probes():
    PRICES.mkdir(exist_ok=True)
    with TemporaryDirectory() as d:
        for name, rows in row_cases():
            print(name, flush=True)
            path = Path(d) / "rows.ndjson"
            path.write_text("\n".join(rows) + "\n")
            out = PRICES / (name + ".json")
            if out.exists():
                check(digest(path) == read(out)["sha256"], "control drift")
                continue
            rec = profiles(FLAT, path, simulate(FLAT, path))
            enriched = {p: census(FLAT, path, int(p), binary=LOCAL) for p in P}
            check(
                all(
                    c["schema_hash"] == rec["schema_hash"]
                    and c["rows"] == rec["rows"]
                    and c["bytes"] == rec["bytes"]
                    for c in enriched.values()
                ),
                "bad census",
            )
            write(
                out,
                dict(
                    **rec,
                    blocks={p: c["blocks"] for p, c in enriched.items()},
                    local=digest(LOCAL),
                ),
                compact=True,
            )


if __name__ == "__main__":
    row_probes()
