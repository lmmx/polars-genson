"""One call of wikidata-pq's own process step for one table of one chunk, in a fresh process.
usage: call.py <src> <kind> <chunk.parquet> [extra]   (GENSON_STREAM_DECODE picks the decoder)
prints JSON: cpu (user+sys of the call), wall, rss_mb (VmHWM), base_mb, sha of every output, error."""
import sys, os, json, time, hashlib, resource, tempfile, traceback
from pathlib import Path
src, kind, path = sys.argv[1], sys.argv[2], Path(sys.argv[3]).resolve()
sys.path.insert(0, src)
tmp = tempfile.TemporaryDirectory(); os.chdir(tmp.name); T = Path(tmp.name)
import polars as pl, pyarrow.parquet as pq
from wikidata import process
import polars_genson
if os.environ.get("QPROFILE"):
    f = process.normalise_from_parquet
    process.normalise_from_parquet = lambda **k: f(**{**k, "profile": True})
hwm = lambda: next(int(l.split()[1]) for l in open("/proc/self/status") if l.startswith("VmHWM")) / 1024
cpu = lambda: sum(getattr(resource.getrusage(resource.RUSAGE_SELF), f) for f in ("ru_utime", "ru_stime"))
total = pq.ParquetFile(path).metadata.num_rows
frame = pl.read_parquet(path, columns=["id", "sitelinks"]) if kind == "sitelinks" else None
base = hwm(); res = {"kind": kind}
t, c, u = time.perf_counter(), cpu(), resource.getrusage(resource.RUSAGE_SELF).ru_utime
try:
    if kind == "claims":
        process.normalise_claims_direct(path, T/"claims.parquet", T/"lookup.parquet", T/"quarantine.parquet", total)
    elif kind == "sitelinks":
        process.normalise_sitelinks(frame).write_parquet(T/"sitelinks.parquet")
    else:
        process.normalise_map_direct(path, T/f"{kind}.parquet", key=kind, lists=kind == "aliases")
except (Exception, SystemExit) as e:
    res["error"] = f"{type(e).__name__}: {e}".replace(tmp.name, "TMP")
res |= {"cpu": cpu()-c, "user": resource.getrusage(resource.RUSAGE_SELF).ru_utime-u, "wall": time.perf_counter()-t, "rss_mb": hwm(), "base_mb": base}
res["out"] = {str(p.relative_to(T)): hashlib.sha256(p.read_bytes()).hexdigest()[:16] for p in sorted(T.rglob("*")) if p.is_file() and p.suffix != ".lock"}
print("RESULT " + json.dumps(res))
