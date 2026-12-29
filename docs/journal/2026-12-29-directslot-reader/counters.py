"""Review an expanded stock Callgrind panel even when the design stops before wall."""
import csv
import json
from pathlib import Path
import sys

from subjects import S1

HERE = Path(__file__).resolve().parent
Q = HERE.with_name("2026-12-29-directslot-qualification")
old = dict(map(json.loads, (Q / "raw.jsonl").read_text().splitlines()))
dest = Path(sys.argv[1])
if len(sys.argv) == 3:
    with (dest / "panel.jsonl").open("x") as f:
        for path in sorted(Path(sys.argv[2]).glob("cg-*.json")):
            print(json.dumps([path.stem, json.loads(path.read_text())], separators=(",", ":")), file=f)
data = dict(map(json.loads, (dest / "panel.jsonl").read_text().splitlines()))
assert len(data) == 12 and __debug__
arms = {r["arm"] for r in map(json.loads, (dest / "cg.jsonl").read_text().splitlines())}
print("name", "S1_Ir", "L1_Ir", "Ir_ratio", "S1_Bm", "L1_Bm", "Bm_ratio", "status", sep="\t")
for row in csv.DictReader((Q / "counters.tsv").read_text().splitlines(), delimiter="\t"):
    n = row["name"]
    if n == "adv_shuffled_500":
        print(n, *(["-"] * 6), "MISSING", sep="\t")
        continue
    key = f"cg-{n}-1"
    pair = data.pop(key)
    assert pair[0]["arm"] == S1 and {r["arm"] for r in pair} == arms
    for r, ref in zip(pair, old[key], strict=True):
        assert all(r[k] == ref[k] for k in ("hashes", "rows", "bytes", "action", "pair"))
        assert r["samples"][0][0] == ref["samples"][0][0]
    a, b = [r["events"]["Ir"] for r in pair]
    x, y = [r["events"]["Bcm"] + r["events"]["Bim"] for r in pair]
    status = []
    if n.startswith("wd_"):
        status.append("diagnostic")
    elif b > a * (0.95 if n == "churn_giant_16" else 1):
        status.append("Ir")
    if n == "pr336_mixed_500" and y > x * 1.02:
        status.append("Bm")
    print(n, a, b, f"{b/a:.6f}", x, y, f"{y/x:.6f}", ",".join(status) or "ok", sep="\t")
assert not data
