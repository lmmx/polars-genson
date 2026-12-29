import json, sys, statistics as S, collections

for f in sys.argv[1:]:
    R = [json.loads(l) for l in open(f)]
    print(f, "crash", sum("crash" in r for r in R), "err", sum("error" in r for r in R))
    G = collections.defaultdict(list)
    for r in R:
        G[r["name"], r["mode"]].append(r)
    for n in dict.fromkeys(r["name"] for r in R):
        same = len({json.dumps(r["out"]) for m in ("00", "10", "01", "11") for r in G[n, m]}) == 1
        b = {x["round"]: x for x in G[n, "00"]}
        o = f"{n:15} same={same} base cpu {S.median(x['cpu'] for x in b.values()):.3f} wall {S.median(x['wall'] for x in b.values()) * 1e3:.0f}ms"
        for m in ("10", "01", "11"):
            c = [b[x["round"]]["cpu"] / x["cpu"] for x in G[n, m]]
            w = [b[x["round"]]["wall"] / x["wall"] for x in G[n, m]]
            o += f" | {m} cpu {S.median(c):.2f} wall {S.median(w):.2f} [{min(w):.2f}-{max(w):.2f}] rss {S.median(x['rss_mb'] for x in G[n, m]) - S.median(x['rss_mb'] for x in b.values()):+.0f}"
        print(o)
