"""Extension records have no target times and must reconcile with the old witnesses."""

from pathlib import Path
from tempfile import TemporaryDirectory
import polars as pl

from shared import LOCAL, P, VERSION, check, digest
from merge.census import census
from trace_work import materialize
from capture import distill as base_trace
from projector import validate as validate_base
from physical import layout

EVENTS = {
    "key_visits",
    "key_hits",
    "object_visits",
    "object_hits",
    "lookup_hits",
    "new_members",
}
OLD = {"rows", "states", "joins", "objects", "keys"}


def number(v):
    return type(v) is int and v >= 0


def checked(blocks, extras):
    check(len(blocks) == len(extras) > 0, "incomplete reuse coverage")
    result = []
    for v, e in zip(blocks, extras, strict=True):
        check(
            set(v) == OLD
            and set(e) == EVENTS
            and all(map(number, v.values()))
            and all(map(number, e.values())),
            "invalid row counters",
        )
        b = v | e
        made = b["object_visits"] - b["object_hits"] - b["lookup_hits"]
        check(
            b["key_visits"] >= b["key_hits"] + b["keys"]
            and 0 <= made <= b["objects"]
            and b["states"] >= 6
            and b["new_members"] >= b["keys"]
            and b["object_visits"] > 0
            and made >= 1
            and (made != b["objects"] or b["new_members"] <= b["key_visits"]),
            "inconsistent path counters",
        )
        result.append(b)
    return result


def reuse(spec, path, anchor, p, blocks):
    c = census(spec, path, int(p), binary=LOCAL)
    check(
        all(
            c[k] == anchor["census"][k]
            for k in (
                "schema_hash",
                "rows",
                "input_rows",
                "bytes",
                "route",
                "growth",
                "admitted",
                "accumulator",
                "distinct",
            )
        ),
        "different workload",
    )
    data = c["blocks"]
    check([{k: b[k] for k in OLD} for b in data] == blocks, "changed tables")
    extras = [{k: b[k] for k in sorted(EVENTS)} for b in data]
    checked(blocks, extras)
    return extras


def load_strings(path, spec):
    if path.suffix == ".parquet":
        return pl.read_parquet(path, columns=[spec[1]])[spec[1]].drop_nulls().to_list()
    if path.name.endswith(".array.json"):
        return [path.read_bytes().decode()]
    return [
        s.removesuffix("\r")
        for s in path.read_bytes().decode().split("\n")
        if s.strip()
    ]


def needs_paths(t):
    # Wrapped fields call key_id directly. They do not visit row_key, and
    # have neither the same coverage nor the same prices as the flat probes.
    return t["census"]["route"] == "interned" and t["spec"][2] == "default_ndjson"


def augment(t, path):
    path = Path(path)
    check(t["sha256"] == digest(path), "unmatched source")
    spec = t["spec"]
    rows = load_strings(path, spec)
    sizes = [len(r.encode()) for r in rows]
    check(len(rows) == t["rows"] and sum(sizes) == t["bytes"], "data changed")
    paths = None
    if needs_paths(t):
        samples = []
        with TemporaryDirectory() as tmp:
            for a in t["samples"]:
                sub, info = materialize(rows, a["rows"], spec, Path(tmp))
                check(all(a[k] == v for k, v in info.items()), "changed slice")
                samples.append(reuse(spec, sub, a, "1", a["census"]["blocks"]))
        paths = dict(
            driver=digest(LOCAL),
            samples=samples,
            blocks={p: reuse(spec, path, t, p, t["arenas"][p]) for p in P},
        )
    result = dict(
        version=VERSION,
        primary=t,
        reuse=paths,
        physical=layout(path, sizes, t["sched"]) if spec[0] != "infer" else None,
    )
    validate(result)
    return result


def distill(spec, path):
    return augment(base_trace(spec, path), path)


def physical_check(s, t):
    check(
        set(s) == {"groups", "readers", "footer"}
        and number(s["footer"])
        and s["footer"] > 0
        and set(s["readers"]) == set(P)
        and s["groups"],
        "missing layout",
    )
    ends = [0]
    for g in s["groups"]:
        check(
            set(g) == {"rows", "codec", "offset_index", "compressed", "decoded"}
            and all(
                number(g[k]) and g[k] > 0 for k in ("rows", "compressed", "decoded")
            )
            and type(g["offset_index"]) is bool
            and isinstance(g["codec"], str)
            and g["codec"],
            "invalid row group",
        )
        ends.append(ends[-1] + g["rows"])
    check(ends[-1] == t["rows"], "row group accounting")
    cuts = {0: 0, t["rows"]: t["bytes"]}
    for p in P:
        stages = t["sched"][p]["stages"]
        offset = count = 0
        for size, n in zip(
            stages["decode"]["weights"], stages["conform"]["weights"], strict=True
        ):
            offset += size
            count += n
            check(cuts.setdefault(count, offset) == offset, "different decoded prefix")
    for p, readers in s["readers"].items():
        ws = t["sched"][p]["stages"]["parquet_read"]["weights"]
        check([r["rows"] for r in readers] == (ws or [t["rows"]]), "reader dispatch")
        start = payload = 0
        for r in readers:
            check(
                set(r) == {"rows", "bytes", "start", "groups", "skip", "tail"}
                and all(map(number, r.values()))
                and min(r["bytes"], r["groups"]) > 0,
                "invalid reader",
            )
            first = r["start"]
            last = first + r["groups"] - 1
            end = start + r["rows"]
            check(
                last < len(ends) - 1
                and ends[first] <= start < ends[first + 1]
                and ends[last] < end <= ends[last + 1]
                and start - ends[first] == r["skip"]
                and ends[last + 1] - end == r["tail"]
                and (r["skip"] == 0 or s["groups"][first]["offset_index"])
                and (r["tail"] == 0 or s["groups"][last]["offset_index"]),
                "bad row group intersection",
            )
            start = end
            payload += r["bytes"]
            check(cuts.setdefault(end, payload) == payload, "inconsistent byte cut")
    check(
        sorted(set(cuts.values())) == [cuts[j] for j in sorted(cuts)],
        "byte prefix mismatch",
    )


def validate(d):
    check(
        set(d) == {"version", "primary", "reuse", "physical"}
        and d["version"] == VERSION,
        "unsupported distillate",
    )
    t = d["primary"]
    route = validate_base(t)
    e = d["reuse"]
    if needs_paths(t):
        check(
            isinstance(e, dict)
            and set(e) == {"driver", "samples", "blocks"}
            and len(e["driver"]) == 64
            and set(e["blocks"]) == set(P)
            and len(e["samples"]) == len(t["samples"]),
            "missing path witnesses",
        )
        for a, x in zip(t["samples"], e["samples"], strict=True):
            checked(a["census"]["blocks"], x)
        totals = set()
        for p in P:
            b = checked(t["arenas"][p], e["blocks"][p])
            totals.add(
                tuple(sum(r[k] for r in b) for k in ("key_visits", "object_visits"))
            )
        check(len(totals) == 1, "different row visits")
    else:
        check(e is None, "inapplicable path witness")
    if t["spec"][0] == "infer":
        check(d["physical"] is None, "unexpected physical layout")
    else:
        check(isinstance(d["physical"], dict), "missing physical layout")
        physical_check(d["physical"], t)
    return route
