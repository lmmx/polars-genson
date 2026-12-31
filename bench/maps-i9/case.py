"""One process of one build: a warm-up call, then timed calls until 0.25 s (2 to 15). Prints JSON.

case.py <case> <data dir> <generated dir> <scratch dir>
"""

import hashlib
import json
import resource
import sys
import time
from pathlib import Path

import polars_genson as pg
import pyarrow as pa
import pyarrow.parquet as pq

name, data, made, scratch = sys.argv[1], *map(Path, sys.argv[2:5])
CLAIMS = dict(
    ndjson=True,
    map_threshold=0,
    unify_maps=True,
    no_unify={"qualifiers"},
    force_field_types={"mainsnak": "record"},
    force_scalar_promotion={
        "mainsnak",
        "datavalue",
        "precision",
        "latitude",
        "longitude",
    },
)
out, lookup, pruned = (scratch / f"{x}.parquet" for x in ("out", "lookup", "pruned"))
fmt = "parquet"

if name.startswith("wd/"):  # wikidata-pq's own calls on its own chunks
    _, chunk, col, fmt, *known = name.split("/")
    source = made / f"{chunk}.parquet"
    o = dict(
        ndjson=True,
        wrap_root=col,
        map_threshold=0,
        map_encoding="kv",
        keep_columns=["id"],
    )
    if col == "claims":
        o |= CLAIMS | dict(
            extract_invariants={
                "labels": "id",
                "property-labels": "property",
                "unit-labels": "unit",
            },
            lookup_output_path=str(lookup),
            prune={"mainsnak__string", "value__string", "value", "error"},
            prune_output_path=str(pruned),
        )
    if known:
        o["avro_schema"] = (data / "claims-before-172.avsc").read_text()
elif name.startswith("made/"):  # written by rows.py
    col, source = "row", made / f"{name[5:]}.parquet"
    o = dict(ndjson=True, keep_columns=["id"], unify_maps=name == "made/id_of_id")
else:  # the workloads of the earlier qualification and its reviews
    n = name[3:]
    col, source, o = "row", data / f"wl_{n}.parquet", {}
    if n == "real_labels_pq":
        o["wrap_root"] = "labels"
    if n == "real_claims_pq":
        o |= CLAIMS
    if n in ("real_x1818_l12_def", "real_prune_sensors", "syn_flat_50k"):
        o["ndjson"] = True
    if "wide" in n:
        o["map_threshold"] = 2000
    if n == "ho_forced_map_nested_10k":
        o["force_field_types"] = {"attrs": "map"}
    if n == "p2_ho_forced_map_3field_12k":
        o["force_field_types"] = {"metrics": "map"}
    if n == "adv_struct_to_map_late_5k":
        o |= dict(wrap_root="m", map_max_required_keys=1)


def call():
    """The whole call, as a user makes it. An error is a result too."""
    try:
        r = pg.normalise_from_parquet(
            str(source),
            col,
            str(out) if fmt == "parquet" else None,
            typed=True,
            output_format=fmt,
            **o,
        )
        return pa.table(r) if fmt == "arrow" else None
    except Exception as e:  # noqa: BLE001
        return f"{type(e).__name__}: {e}"


class Hash:
    """A file that keeps only the hash of what is written to it."""

    def __init__(self):
        self.h, self.n, self.closed = hashlib.sha256(), 0, False

    def write(self, b):
        self.h.update(b)
        self.n += len(b)
        return len(b)

    def tell(self):
        return self.n

    def flush(self):
        pass

    def close(self):
        self.closed = True

    def readable(self):
        return False

    def writable(self):
        return True

    def seekable(self):
        return False


def routes():
    """Say how rows were read since last asked. The published 1.7.1 cannot."""
    f = getattr(pg._polars_genson, "_routes_taken", None)
    return sorted({k for k, v in f() if v}) if f else None


call()
first = routes()
wall, cpu, r = [], [], None
while len(wall) < 2 or (sum(wall) < 250 and len(wall) < 15):
    del r
    u = resource.getrusage(resource.RUSAGE_SELF)
    s = time.perf_counter()
    r = call()
    wall.append((time.perf_counter() - s) * 1e3)
    v = resource.getrusage(resource.RUSAGE_SELF)
    cpu.append((v.ru_utime + v.ru_stime - u.ru_utime - u.ru_stime) * 1e3)
taken = routes()
assert first == taken, f"the warm-up read the rows {first}, the timed calls {taken}"
peak = next(x.split()[1] for x in open("/proc/self/status") if x.startswith("VmHWM"))

# the last call's output, whole: files byte for byte (their metadata included), Arrow with its schema
sink = Hash()
if isinstance(r, str):
    sink.write(r.encode())
elif r is not None:
    with pa.ipc.new_stream(pa.PythonFile(sink, "w"), r.schema) as w:
        w.write_table(r.combine_chunks())
if not isinstance(r, str):
    for f in (out, lookup, pruned):
        if f.exists():
            sink.write(f.name.encode() + f.read_bytes())
print(
    json.dumps(
        dict(
            wall=wall,
            cpu=cpu,
            peak_mb=int(peak) / 1024,
            sha=sink.h.hexdigest(),
            bytes=sink.n,
            error=r[:300] if isinstance(r, str) else None,
            rows=pq.ParquetFile(source).metadata.num_rows,
            routes=taken,
        )
    )
)
