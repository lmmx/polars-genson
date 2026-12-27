import json,sys,collections
R=collections.defaultdict(dict)
for l in open(sys.argv[1]):
    r=json.loads(l); r.get("out",{}).pop("releases/20261221/schema/claims.json",None); R[r["name"]].setdefault(r["mode"],[]).append(r)
bad=0
for n,m in R.items():
    k={x:{json.dumps([r.get("out"),r.get("error"),r.get("crash")],sort_keys=True) for r in rs} for x,rs in m.items()}
    same=len(set().union(*k.values()))==1; bad+=not same
    cpu={x:min(r.get("cpu",0) for r in rs) for x,rs in m.items()}
    r=next(iter(m.values()))[0]
    print(f"{n:28} {'same' if same else 'DIFF'} files={len(r.get('out',{}))} "+" ".join(f"{x}={v:.2f}" for x,v in cpu.items())+"  "+(r.get("error") or r.get("crash") or "")[:110].replace("\n"," "))
print("differences:",bad)
