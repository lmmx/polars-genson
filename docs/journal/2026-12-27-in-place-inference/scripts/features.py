"""Every build of in_place_bench (its features), shipped and in place: features.py <threads> <rounds>"""

import json, os, subprocess, statistics as S, sys

D = "/home/user/data/"
B = "/home/user/bin/"
C = [(f"{c}_claims", D + f"wd/{c}.parquet", "claims", "claims") for c in ("c0", "s30", "s90")]
C += [(f"{c}_{f}", D + f"wd/{c}.parquet", f, "map:" + f) for c, f in (("c0", "labels"), ("s30", "descriptions"))]
C += [
    ("c0_sitelinks_forced", D + "wd/c0.parquet", "sitelinks", "forced:sitelinks"),
    ("pp_claims", D + "synth/pp_claims.ndjson", "-", "claims"),
]
C += [
    (n, D + f"synth/{n}.ndjson", "-", "default")
    for n in ("narrow", "wide", "hetero", "nested", "churn_records", "text_few", "late_churn", "skew")
]
A = [
    ("bench", 0),
    ("c-base", 0),
    ("bench", 1),
    ("c-base", 1),
    ("c-typed", 0),
    ("c-typed", 1),
    ("c-both", 0),
    ("c-both", 1),
]
T = sys.argv[1]
N = int(sys.argv[2])
print("input | " + " | ".join(f"{b}:{i}" for b, i in A) + "   (ms, then RSS MB)")
for n, p, c, m in C:
    R = {a: [] for a in A}
    for r in range(N):
        for a in A if r % 2 == 0 else A[::-1]:
            R[a].append(
                json.loads(
                    subprocess.run(
                        [B + a[0], p, c, m],
                        env={**os.environ, "GENSON_IN_PLACE": str(a[1]), "RAYON_NUM_THREADS": T},
                        capture_output=True,
                        text=True,
                        check=True,
                    ).stdout
                )
            )
    ok = len({x["schema"] for a in A for x in R[a]}) == 1
    f = lambda k, s: " | ".join(f"{S.median(x[k] for x in R[a]) * s:.4g}" for a in A)
    print(n, T + "T", "same" if ok else "DIFF", "|", f("wall", 1e3), "||", f("rss_kb", 1 / 1024), flush=True)
