"""Dump lines -> 10,000-line chunks through wikidata-pq's own split; report parts left as JSON."""
import sys, os, json, time
from pathlib import Path
name = sys.argv[1]; out = Path("/tmp/wpq")/name; out.mkdir(parents=True, exist_ok=True)
sys.path.insert(0, "/home/user/lmmx/wikidata-pq/src"); os.chdir(out)
from wikidata import dump
raw = open(f"/tmp/dump/{name}/raw.jsonl","rb").read().split(b"\n")
lines = [l.rstrip(b",") for l in raw[1:-1] if l.startswith(b'{"type"') and l.rstrip(b",").endswith(b"}")]
print(name, len(lines), flush=True)
n = int(sys.argv[2]) if len(sys.argv)>2 else 10**9
for c in range(min(n, len(lines)//10000)):
    ls = lines[c*10000:(c+1)*10000]
    (out/f"lines_{c}").write_bytes(b"\n".join(ls)) if c < 2 else None
    e = dump.write_chunk(c, ls, out/"main", out/"scholar")
    for k in ("main","scholar"):
        p = e.get(k)
        if p: print(json.dumps({"range":name,"chunk":c,"set":k,"rows":p["rows"],"claims_json":p.get("claims_json"),"terms_json":p.get("terms_json")}), flush=True)
