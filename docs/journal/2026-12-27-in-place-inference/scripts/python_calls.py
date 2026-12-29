import subprocess, json, os, statistics as S

WD = "/home/user/data/wd/"
for th in "4", "1":
    for kind, f, c in [
        ("infer", "c0", "claims"),
        ("avro", "s30", "claims"),
        ("expr", "s30", "claims"),
        ("norm", "s30", "claims"),
        ("infer", "c0", "labels"),
        ("norm", "c0", "labels"),
        ("expr", "s30", "aliases"),
    ]:
        R = {"0": [], "1": []}
        for r in range(5):
            for m in "01" if r % 2 == 0 else "10":
                q = subprocess.run(
                    ["/home/user/venv/bin/python", "py1.py", kind, WD + f + ".parquet", c],
                    env={
                        **os.environ,
                        "GENSON_IN_PLACE": m,
                        "GENSON_STREAM_DECODE": "0",
                        "RAYON_NUM_THREADS": th,
                        "POLARS_MAX_THREADS": th,
                    },
                    capture_output=True,
                    text=True,
                )
                if not q.stdout:
                    print(q.stderr[-500:])
                    raise SystemExit
                R[m].append(json.loads(q.stdout.splitlines()[-1]))
        med = lambda m, k: S.median(x[k] for x in R[m])
        print(
            th + "T",
            kind,
            f,
            c,
            "same" if len({x["h"] for m in R for x in R[m]}) == 1 else "DIFF",
            f"wall {med('0', 'wall') * 1e3:.0f}->{med('1', 'wall') * 1e3:.0f}ms x{med('0', 'wall') / med('1', 'wall'):.2f} cpu x{med('0', 'cpu') / med('1', 'cpu'):.2f} rss {med('0', 'rss'):.0f}->{med('1', 'rss'):.0f}",
            flush=True,
        )
