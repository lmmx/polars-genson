"""Inspect raw screening records, recomputing all ratios against the paired S1."""
from collections import defaultdict
import json
from pathlib import Path
import sys

from subjects import S1

def read(path):
    pairs = defaultdict(list)
    for line in Path(path).read_text().splitlines():
        r = json.loads(line)
        pairs[r["name"], r["t"], r["pair"], r["action"]].append(r)
    for (name, t, idx, action), rows in pairs.items():
        a, b = rows[::(-1) ** idx]
        assert a["arm"] == S1 and b["arm"] != a["arm"]
        assert all(a[key] == b[key] for key in ("rows", "bytes", "hashes"))
        if action == "check":
            assert a["route"] == b["route"]
            continue
        assert a["samples"][0][0] == b["samples"][0][0]
        if action == "alloc":
            x, y = [r["samples"][0][2] for r in (a, b)]
            assert min(x+y) > 0
            print(name, t, idx, action, x[1], y[1], y[1]-x[1], y[2]-x[2], sep="\t")
            continue
        for key in ("Ir", "Bm", "LexerBm"):
            if key == "LexerBm" and "sites" not in a:
                continue
            def value(r):
                e = r["events"]
                if key == "LexerBm":
                    return sum(site[0] for site in r["sites"])
                return e["Ir"] if key == "Ir" else e["Bcm"] + e["Bim"]
            x, y = map(value, (a, b))
            print(name, t, idx, key, x, y, f"{100*(y/x-1):+.3f}%", sep="\t")

if __name__ == "__main__":
    for path in sys.argv[1:]:
        read(path)
