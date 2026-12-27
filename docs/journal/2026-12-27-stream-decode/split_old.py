"""The same chunks split against the claims.avsc before wikidata-pq#172: which parts misfit for real."""
import sys, os, json
from pathlib import Path
name = sys.argv[1]; out = Path("/tmp/wpqold")/name; out.mkdir(parents=True, exist_ok=True)
sys.path.insert(0, "/tmp/wpq-old"); os.chdir(out)
from wikidata import dump
raw = open(f"/tmp/dump/{name}/raw.jsonl","rb").read().split(b"\n")
lines = [l.rstrip(b",") for l in raw[1:-1] if l.startswith(b'{"type"') and l.rstrip(b",").endswith(b"}")]
for c in range(len(lines)//10000):
    e = dump.write_chunk(c, lines[c*10000:(c+1)*10000], out/"main", out/"scholar")
    for k in ("main","scholar"):
        p = e.get(k)
        if p: 
            print(json.dumps({"range":name,"chunk":c,"set":k,"rows":p["rows"],"claims_json":p.get("claims_json"),"terms_json":p.get("terms_json")}), flush=True)
            f = out/k/"routed"/f"chunk_{c}.parquet"
            if not p.get("claims_json"): f.unlink()
