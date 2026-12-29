"""Exercise actual removals in the same binaries. The two loader presets differ
only in the prune names when reading the identical seven-row CLI fixture.
"""

import argparse
import contextlib
import itertools
import json
import tempfile
from collections import defaultdict
from pathlib import Path
from statistics import median

from check_lifetime import PARENTS
from lifetime import run

ROOT = Path(__file__).resolve().parents[3]
FIXTURE = ROOT / "genson-cli/tests/data/claims_prune.jsonl"
PRESETS = {
    "empty": ("real_x1818_l12_wiki", "claims/x1818_L12.jsonl"),
    "active": ("real_pp_claims_30", "claims_fixture_x30.jsonl"),
}
ARMS = {"research": ["base", "c1", "c2", "c3"], "isolated": ["base", "record"]}


def side_output(buf):
    assert buf[0] in (0, 1)
    pos = 1
    values = []
    while pos < len(buf):
        assert buf[pos] in (0, 1)
        pos += 1
        for field in ("ipc", "prune"):
            size = int.from_bytes(buf[pos : pos + 8], "little")
            pos += 8
            assert size > 0 and pos + size <= len(buf)
            if field == "prune":
                values.extend(json.loads(buf[pos : pos + size]))
            pos += size
    assert pos == len(buf)
    return values


def collect(mode, q, r):
    folders = [q.resolve(), r.resolve()]
    fixture = FIXTURE.read_bytes()
    with tempfile.TemporaryDirectory() as td, contextlib.chdir(td):
        for _, name in PRESETS.values():
            p = Path("genson-cli/tests/data") / name
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(fixture)
        widths = [1] if mode == "ir" else [1, 4]
        natives = [0, 1] if mode == "verify" else [0]
        for label, consumer, t, native in itertools.product(
            PRESETS, ["pipe", "metadata"], widths, natives
        ):
            for (series, arms), folder in zip(ARMS.items(), folders, strict=True):
                order = (arms + arms[::-1]) * 4 if mode == "wall" else arms
                for i, arm in enumerate(order):
                    d = run(
                        folder,
                        arm,
                        PRESETS[label][0],
                        consumer,
                        t,
                        mode,
                        Path(td),
                        native,
                    )
                    assert d.pop("corpus") == PRESETS[label][0]
                    assert d["processed"] == d["decoded"] == 7
                    if mode == "verify":
                        d["pruned"] = side_output(
                            (Path(td) / (arm + ".ipc")).read_bytes()
                        )
                    if mode == "wall":
                        d["round"] = i // len(arms)
                    print(
                        json.dumps(
                            {"series": series, "pruning": label, **d},
                            separators=(",", ":"),
                        ),
                        flush=True,
                    )


def audit(folder):
    data = {}
    reference = {}
    for mode in ["verify", "ir", "alloc", "wall"]:
        groups = defaultdict(list)
        for line in (folder / (mode + ".jsonl")).read_text().splitlines():
            d = json.loads(line)
            groups[
                d["series"], d["pruning"], d["consumer"], d["threads"], d["native"]
            ].append(d)
        assert set(groups) == set(
            itertools.product(
                ARMS,
                PRESETS,
                ["pipe", "metadata"],
                [1] if mode == "ir" else [1, 4],
                [0, 1] if mode == "verify" else [0],
            )
        )
        for key, rows in groups.items():
            series, label, consumer, t, native = key
            arms = ARMS[series]
            if mode == "wall":
                assert len(rows) in [8 * len(arms), 16 * len(arms)]
                order = (arms + arms[::-1]) * (len(rows) // (2 * len(arms)))
            else:
                order = arms
            assert [d["arm"] for d in rows] == order
            for i, d in enumerate(rows):
                assert d["processed"] == d["decoded"] == 7
                assert d["direct_arrow"] == (d["arm"] == "c3")
                assert d.get("hit", False) == (d["arm"] == "record")
                if mode == "wall":
                    assert d["round"] == i // len(arms)
                if mode == "verify":
                    assert d["error"] is None and d["decode_bytes"] > 1
                    assert [x["row"] for x in d["pruned"]] == (
                        [1, 2, 4, 5] if label == "active" else []
                    )
                    assert d["schema_bytes"] == (
                        1843 if label == "active" and consumer == "metadata" else 2148
                    )
                    for k, v in [
                        (("pruned", label), d["pruned"]),
                        (("ipc", label, t, native), d["ipc_sha256"]),
                        (
                            ("schema", label == "active" and consumer == "metadata"),
                            d["schema_sha256"],
                        ),
                    ]:
                        assert reference.setdefault(k, v) == v
        data[mode] = groups
    for t, native in itertools.product([1, 4], [0, 1]):
        assert (
            reference["ipc", "empty", t, native]
            != reference["ipc", "active", t, native]
        )
    print(
        "series,consumer,pruning,threads,arm,parent,Ir_1T,bytes,wall_ms,Ir_parent_pct,bytes_parent_pct,wall_parent_pct"
    )
    for key, rows in sorted(data["wall"].items()):
        series, label, consumer, t, native = key
        stats = {}
        for arm in ARMS[series]:
            ir = next(
                d["ir"]
                for d in data["ir"][series, label, consumer, 1, native]
                if d["arm"] == arm
            )
            allocated = next(
                d["heap"][1] for d in data["alloc"][key] if d["arm"] == arm
            )
            wall = median(d["wall_ns"] for d in rows if d["arm"] == arm) / 1e6
            vals = (ir, allocated, wall)
            stats[arm] = vals
            parent = PARENTS[arm]
            pct = [
                round((v / w - 1) * 100, 2)
                for v, w in zip(vals, stats[parent], strict=True)
            ]
            print(
                series,
                consumer,
                label,
                t,
                arm,
                parent,
                ir,
                allocated,
                round(wall, 4),
                *pct,
                sep=",",
            )


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("mode", choices=["verify", "alloc", "ir", "wall", "check"])
    p.add_argument("folder", type=Path)
    p.add_argument("isolated", type=Path, nargs="?")
    args = p.parse_args()
    if args.mode == "check":
        audit(args.folder)
    else:
        collect(args.mode, args.folder, args.isolated)
