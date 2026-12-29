import subprocess, json, os, glob, statistics as S

B = "/home/user/bin/"
C = [
    (f"/home/user/data/synth/{n}.ndjson", "-", "default")
    for n in ("threads_30", "threads_15", "threads_small", "text_few", "churn_lists")
]
C += [
    (p, "claims", "claims")
    for p in sorted(glob.glob("/home/user/data/misfit/*/*.parquet"))
    + [f"/home/user/data/wd/{x}.parquet" for x in ("c0", "r10", "r30", "r50", "r70", "r90", "s50", "s90")]
] + [
    ("/home/user/data/synth/pp_claims.ndjson", "-", "claims"),
    ("/home/user/data/wd/c0.parquet", "sitelinks", "map:sitelinks"),
    ("/home/user/data/wd/c0.parquet", "labels", "map:labels"),
]
for p, c, m in C:
    o = "/".join(p.split("/")[-2:]) + " " + c
    for t in ("1", "4", "16", "64"):
        R = {k: [] for k in ("off", "head", "new")}
        for r in range(3):
            for k in R:
                b = B + ("bench-head" if k == "head" else "bench")
                R[k].append(
                    json.loads(
                        subprocess.run(
                            [b, p, c, m],
                            env={**os.environ, "GENSON_IN_PLACE": "0" if k == "off" else "1", "RAYON_NUM_THREADS": t},
                            capture_output=True,
                            text=True,
                        ).stdout
                    )
                )
        md = {k: S.median(x["wall"] for x in R[k]) * 1e3 for k in R}
        ok = len({x["schema"] for k in R for x in R[k]}) == 1
        o += f" | {t}T off {md['off']:.0f} head {md['off'] / md['head']:.2f}x new {md['off'] / md['new']:.2f}x{'' if ok else ' DIFF'}"
    print(o, flush=True)
