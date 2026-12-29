"""Verify a complete paired parity run even before collecting elapsed times."""
import json
from pathlib import Path
import sys

from subjects import S1
from collections import Counter

here = Path(__file__).resolve().parent
q = here.with_name("2026-12-29-directslot-qualification")
old = {k: v for k, v in map(json.loads, (q / "raw.jsonl").read_text().splitlines())
       if k.startswith("check-")}
out = Path(sys.argv[1]) / "parity.jsonl"
if len(sys.argv) == 4:
    with out.open("x") as f:
        for path in sorted(Path(sys.argv[3]).glob("check-*.json")):
            print(json.dumps([path.stem, json.loads(path.read_text())], separators=(",", ":")), file=f)
data = dict(map(json.loads, out.read_text().splitlines()))
assert __debug__ and len(data) == 107 and data.keys() == old.keys()
routes = Counter()
for k, records in data.items():
    assert [r["arm"] for r in records] == [S1, sys.argv[2]]
    for r, ref in zip(records, old[k], strict=True):
        assert dict(r, arm=ref["arm"]) == ref
    assert records[0]["route"] == records[1]["route"]
    routes[tuple(records[0]["route"])] += 1
print(len(data), "verified pairs", routes)
