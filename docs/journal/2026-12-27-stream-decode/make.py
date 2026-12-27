"""Derived chunks: rows perturbed at their end (the latest an abort can come), and an evolving field."""
import sys, os, json, random
from pathlib import Path
import polars as pl
D = Path("/tmp/q/derived"); D.mkdir(exist_ok=True)
src = pl.read_parquet("/tmp/q/json/tail/main/routed/chunk_1.parquet")
def dup_end(col, val):
    def f(s):
        d = json.loads(s)
        return s if not d else s[:-1] + f',{json.dumps(next(iter(d)))}:{val}}}'
    return f
def quarantined(s):
    d = json.loads(s)
    if not d: return s
    st = d[list(d)[-1]][-1]; st["mainsnak"].pop("datavalue", None); st["mainsnak"].pop("datavalue_type", None); st["mainsnak"]["error"] = "no such property"
    return json.dumps(d, ensure_ascii=False, separators=(",", ":"))
def field(s):
    d = json.loads(s)
    if d: next(iter(d.values()))[0]["mainsnak"]["zz_evolve"] = "found mid-run"
    return json.dumps(d, ensure_ascii=False, separators=(",", ":"))
def badtype(s):
    d = json.loads(s)
    if d: next(iter(d.values()))[0]["rank"] = 7
    return json.dumps(d, ensure_ascii=False, separators=(",", ":"))
def cut(s): return s[:-1]
random.seed(1); order = list(range(src.height)); random.shuffle(order)
def write(name, col, f, rate):
    pick = set(order[:max(1, round(rate*src.height))])
    vals = [f(s) if i in pick else s for i, s in enumerate(src[col].to_list())]
    src.select("id", "sitelinks").with_columns(pl.Series(col, vals)).write_parquet(D/f"{name}.parquet")
for r, tag in ((0.01, "1"), (0.1, "10"), (1.0, "100")):
    write(f"claims_dup{tag}", "claims", dup_end("claims", "[]"), r)
    write(f"labels_dup{tag}", "labels", dup_end("labels", '"x"'), r)
    write(f"claims_quar{tag}", "claims", quarantined, r)
write("claims_evolve", "claims", field, 0.0001)
write("claims_badtype", "claims", badtype, 0.0001)
write("claims_cut1", "claims", cut, 0.01)
write("labels_cut1", "labels", cut, 0.01)
write("labels_int", "labels", lambda s: s[:-1] + (',"en-x":5}' if len(s) > 2 else '}'), 0.0001)
def at(name, idx, f):
    pick = set(idx); vals = [f(s) if i in pick else s for i, s in enumerate(src["claims"].to_list())]
    src.select("id", "sitelinks").with_columns(pl.Series("claims", vals)).write_parquet(D/f"{name}.parquet")
b = -(-src.height // 16)
at("claims_lastrow", [min(i + b, src.height) - 1 for i in range(0, src.height, b)], dup_end("claims", "[]"))
at("claims_phase", [i for i in range(src.height) if i % b >= b // 2], dup_end("claims", "[]"))
big = pl.read_parquet("/tmp/q/json/head/main/routed/chunk_0.parquet").with_columns(n=pl.col("claims").str.len_bytes()).sort("n", descending=True).head(16)
f = dup_end("claims", "[]")
big.select("id", "sitelinks", pl.Series("claims", [f(s) for s in big["claims"].to_list()])).write_parquet(D/"claims_giant.parquet")
print(big["n"].to_list())
