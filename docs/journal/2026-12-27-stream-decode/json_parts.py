"""Real dump chunks split by wikidata-pq with every table left as JSON (WIKIDATA_SPLIT_*=json)."""
import sys, os
from pathlib import Path
out = Path("/tmp/q/json"); out.mkdir(exist_ok=True)
sys.path.insert(0, "/home/user/lmmx/wikidata-pq/src"); os.chdir(out)
from wikidata import dump
for name, c in (("p25", 5), ("p50", 7), ("tail", 1), ("head", 0)):
    raw = open(f"/tmp/dump/{name}/raw.jsonl","rb").read().split(b"\n")
    lines = [l.rstrip(b",") for l in raw[1:-1] if l.startswith(b'{"type"') and l.rstrip(b",").endswith(b"}")]
    dump.write_chunk(c, lines[c*10000:(c+1)*10000], out/name/"main", out/name/"scholar")
