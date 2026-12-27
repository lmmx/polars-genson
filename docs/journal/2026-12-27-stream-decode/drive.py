"""Interleaved runs of call.py over workloads and modes. usage: drive.py <out.jsonl> <rounds> <modes,> <name-filter,>"""
import json, os, subprocess, sys
CUR, OLD = "/home/user/lmmx/wikidata-pq/src", "/tmp/wpq-old"
J, D = "/tmp/q/json", "/tmp/q/derived"
W = {}
for r, c in (("p50", 7), ("p50", 8), ("p50", 13), ("tail", 1), ("tail", 5), ("tail", 10)):
    W[f"misfit/{r}-{c}"] = (OLD, "claims", f"/tmp/wpqold/{r}/main/routed/chunk_{c}.parquet", True)
    W[f"fits/{r}-{c}"] = (CUR, "claims", f"/tmp/wpqold/{r}/main/routed/chunk_{c}.parquet", True)
for r, c in (("head", 0), ("p25", 5), ("tail", 1)):
    for k in ("claims", "labels", "descriptions", "aliases", "sitelinks"):
        W[f"json/{r}-{k}"] = (CUR, k, f"{J}/{r}/main/routed/chunk_{c}.parquet", True)
B = "/home/user/polars-genson/bench/data"
W["pp/claims"] = (CUR, "claims", "/tmp/q/pp_claims.parquet", False)
W["pp/labels"] = (CUR, "labels", "/tmp/q/pp_labels.parquet", False)
for f in sorted(os.listdir(D)):
    n = f[:-8]; W[f"adv/{n}"] = (CUR, n.split("_")[0], f"{D}/{f}", True)
def run(name, mode, env={}):
    src, kind, path, release = W[name]
    e = {**os.environ, "HF_HUB_OFFLINE": "1", "GENSON_STREAM_DECODE": mode, "QPROFILE": "1", **env}
    e.pop("WIKIDATA_RELEASE", None)
    if release: e["WIKIDATA_RELEASE"] = "20261221"
    py = "/tmp/venv-pypi" if mode == "pypi" else "/tmp/venv" if mode.startswith("cand") else "/tmp/venv-exp"
    e["GENSON_STREAM_DECODE"] = mode.removeprefix("cand") if mode != "pypi" else "0"
    p = subprocess.run([py + "/bin/python", "/tmp/q/call.py", src, kind, path], env=e, capture_output=True, text=True)
    line = [l for l in p.stdout.splitlines() if l.startswith("RESULT ")]
    if not line: return {"name": name, "mode": mode, "crash": p.stderr[-600:]}, p
    st, prev = {}, None
    for l in p.stderr.splitlines():
        if l.startswith("[cpu] "):
            k, v = l[6:].rsplit(": ", 1); v = float(v)
            if prev is not None: st[k] = st.get(k, 0) + v - prev
            prev = v
    return {"name": name, "mode": mode, "stages": st, **json.loads(line[0][7:])}, p
if __name__ == "__main__":
    out, rounds, modes = sys.argv[1], int(sys.argv[2]), sys.argv[3].split(",")
    filt = sys.argv[4].split(",") if len(sys.argv) > 4 else [""]
    with open(out, "a") as fh:
        for r in range(rounds):
            for name in W:
                if any(name.startswith(f) for f in filt):
                    for m in (modes if r % 2 == 0 else modes[::-1]):
                        res, _ = run(name, m); res["round"] = r; fh.write(json.dumps(res) + "\n"); fh.flush()
