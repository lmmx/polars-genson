"""S1 x M5 on wikidata-pq's process step. usage: fact.py <out.jsonl> <rounds> <threads>"""

import json, os, subprocess, sys

D = "/home/user/data/misfit"
OLD = "/home/user/wpq-old"
CUR = "/home/user/lmmx/wikidata-pq/src"
W = {f"misfit/{f[:-8]}": (OLD, f"{D}/misfit/{f}") for f in sorted(os.listdir(D + "/misfit"))}
W |= {f"fits/{f[:-8]}": (CUR, f"{D}/json/{f}") for f in ("p25-5.parquet", "tail-1.parquet")}
M = ["00", "10", "01", "11"]  # in_place, stream
out, rounds, th = sys.argv[1], int(sys.argv[2]), sys.argv[3]
with open(out, "a") as fh:
    for r in range(rounds):
        for n, (src, p) in W.items():
            order = M[r % 4 :] + M[: r % 4]
            order = order[::-1] if r % 2 else order
            for m in order:
                e = {
                    **os.environ,
                    "HF_HUB_OFFLINE": "1",
                    "WIKIDATA_RELEASE": "20261221",
                    "GENSON_IN_PLACE": m[0],
                    "GENSON_STREAM_DECODE": m[1],
                    "RAYON_NUM_THREADS": th,
                    "POLARS_MAX_THREADS": th,
                }
                q = subprocess.run(
                    ["/home/user/venv/bin/python", "/home/user/comp/call.py", src, "claims", p],
                    env=e,
                    capture_output=True,
                    text=True,
                )
                l = [x for x in q.stdout.splitlines() if x.startswith("RESULT ")]
                res = json.loads(l[0][7:]) if l else {"crash": q.stderr[-800:]}
                fh.write(json.dumps({"name": n, "mode": m, "th": th, "round": r, **res}) + "\n")
                fh.flush()
