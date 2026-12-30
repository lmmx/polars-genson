import subprocess, os, re, statistics as S

D = "/home/user/data/misfit/misfit/"
for th in "14":
    for f in sorted(os.listdir(D)):
        R = {"0": [], "1": []}
        for r in range(9):
            for m in "01" if r % 2 == 0 else "10":
                e = {
                    **os.environ,
                    "HF_HUB_OFFLINE": "1",
                    "WIKIDATA_RELEASE": "20261221",
                    "GENSON_IN_PLACE": m,
                    "GENSON_STREAM_DECODE": "0",
                    "QPROFILE": "1",
                    "RAYON_NUM_THREADS": th,
                    "POLARS_MAX_THREADS": th,
                }
                q = subprocess.run(
                    ["/home/user/venv/bin/python", "call.py", "/home/user/wpq-old", "claims", D + f],
                    env=e,
                    capture_output=True,
                    text=True,
                )
                R[m].append(float(re.search(r"\] infer: ([\d.]+)s", q.stdout + q.stderr)[1]) * 1e3)
        a, b = S.median(R["0"]), S.median(R["1"])
        print(f"{th}T {f[:-8]:8} infer {a:.0f} -> {b:.0f} ms x{a / b:.2f}", flush=True)
