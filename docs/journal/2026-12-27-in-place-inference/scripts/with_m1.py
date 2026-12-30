import subprocess, json, os, statistics as S

B = "/home/user/bin/"
W = "/home/user/data/wd/"
for f, c, m in [
    ("c0", "sitelinks", "forced:sitelinks"),
    ("c0", "labels", "forced:labels"),
    ("c0", "descriptions", "forced:descriptions"),
    ("c0", "claims", "claims"),
    ("s30", "claims", "claims"),
    ("c0", "labels", "map:labels"),
]:
    for t in "14":
        A = {"base": ("bench", "0"), "S1": ("bench", "1"), "M1": ("bench-m1", "0"), "M1+S1": ("bench-m1", "1")}
        R = {k: [] for k in A}
        for r in range(5):
            for k in list(A) if r % 2 else list(A)[::-1]:
                b, s = A[k]
                R[k].append(
                    json.loads(
                        subprocess.run(
                            [B + b, W + f + ".parquet", c, m],
                            env={**os.environ, "GENSON_IN_PLACE": s, "RAYON_NUM_THREADS": t},
                            capture_output=True,
                            text=True,
                        ).stdout
                    )
                )
        print(
            f,
            c,
            m.split(":")[0],
            t + "T",
            "same" if len({x["schema"] for k in R for x in R[k]}) == 1 else "DIFF",
            *(f"{k} {S.median(x['wall'] for x in R[k]) * 1e3:.0f}ms" for k in A),
            flush=True,
        )
