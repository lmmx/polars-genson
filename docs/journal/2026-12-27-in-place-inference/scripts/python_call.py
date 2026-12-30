import sys, time, json, hashlib, resource

sys.path.insert(0, "/home/user/lmmx/wikidata-pq/src")
from wikidata.claims_schema import CLAIMS_INFERENCE_OPTIONS as O
import polars as pl, polars_genson as g

kind, path, col = sys.argv[1:4]
o = dict(O) if col == "claims" else dict(ndjson=True, map_threshold=0, unify_maps=True)
s = pl.read_parquet(path, columns=[col]) if kind == "expr" else None
r0 = resource.getrusage(0)
t = time.perf_counter()
if kind == "infer":
    out = json.dumps(g.infer_from_parquet(path, col, avro=False, **o))
elif kind == "avro":
    out = json.dumps(g.infer_from_parquet(path, col, avro=True, **o))
elif kind == "expr":
    out = json.dumps(s.genson.infer_json_schema(col, **o))
else:
    out = "/tmp/norm.parquet"
    g.normalise_from_parquet(path, col, out, **o)
w = time.perf_counter() - t
r = resource.getrusage(0)
h = hashlib.sha256(open(out, "rb").read() if kind == "norm" else out.encode()).hexdigest()[:16]
print(json.dumps(dict(wall=w, cpu=r.ru_utime + r.ru_stime - r0.ru_utime - r0.ru_stime, rss=r.ru_maxrss / 1024, h=h)))
