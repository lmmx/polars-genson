import json,sys,collections,statistics as S
R=collections.defaultdict(lambda:collections.defaultdict(list))
for l in open(sys.argv[1]):
    r=json.loads(l); R[r["name"]][r["mode"]].append(r)
def dec(r): return sum(v for k,v in r["stages"].items() if k.startswith("decode") or k.startswith("parse+norm"))
def gen(r): return sum(r["stages"].values())
m=lambda xs:S.median(xs)
print(f"{'workload':24}{'n':>3} | decode-stage CPU s: stock  batchM5   row    | whole call CPU: stock batch row | peak RSS MB stock  batch  row")
for n,d in R.items():
    if "0" not in d: continue
    o=[]
    for f in (dec,lambda r:r["cpu"],lambda r:r["rss_mb"]):
        a=m([f(r) for r in d["0"]]); 
        o.append((a,*[ (m([f(r) for r in d[x]])/a-1)*100 if a else 0 for x in ("batch","1") if x in d]))
    print(f"{n:24}{len(d['0']):3} | "+" | ".join(f"{t[0]:8.3f} "+" ".join(f"{x:+6.1f}%" for x in t[1:]) for t in o))
