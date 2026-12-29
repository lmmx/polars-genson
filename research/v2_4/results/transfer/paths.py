"""Separate structural row work from streaming work, then price both per block."""

import math
from statistics import median
from shared import P, HERE, BASE, check, read
from kernels import measure, overhead, component, robust
from evidence import checked
from vocabulary import contrast


def line(y4, y24):
    slope = (y24 - y4) / 20
    return (y4 - 4 * slope, slope)


def counter(t, blocks):
    return [
        checked(a["census"]["blocks"], b)
        for a, b in zip(t["samples"], blocks["samples"], strict=True)
    ], {p: checked(t["arenas"][p], blocks["blocks"][p]) for p in P}


def flat(block):
    made = block["object_visits"] - block["object_hits"] - block["lookup_hits"]
    return (
        block["object_visits"] == block["rows"]
        and block["joins"] == 0
        and block["objects"] == made == block["states"] - 6
        and block["key_visits"] > 0
    )


def fixed(b, unit):
    return (
        unit["block"]
        + b["keys"] * unit["key"]
        + (b["key_visits"] - b["key_hits"]) * unit["miss"]
        + (b["object_visits"] - b["object_hits"]) * unit["lookup"]
        + b["objects"] * unit["new"]
        + b["new_members"] * unit["member"]
    )


def derive(controls):
    # Change masks within a four-block, constant-width, fixed-key stream.
    def path(w, kind):
        return controls[f"path-{w}-{kind}"]

    def ir(c):
        return c["counts"]["rows"]["Ir"]

    def new(c, p):
        return sum(b["objects"] for b in c["blocks"][p])

    def creation(w, p, f):
        hi, lo = path(w, "build"), path(w, "lookup")
        check(
            hi["bytes"] == lo["bytes"] and hi["rows"] == lo["rows"], "unmatched masks"
        )
        return (f(hi) - f(lo)) / (new(hi, p) - new(lo, p))

    def miss(w):
        a, b = path(w, "permute"), path(w, "alt")
        check(
            a["bytes"] == b["bytes"] and new(a, "1") == new(b, "1"),
            "unmatched key order",
        )
        return (ir(a) - ir(b)) / sum(r["key_hits"] for r in b["blocks"]["1"])

    def lookup(w):
        a, b = path(w, "alt"), path(w, "repeat")
        check(
            a["bytes"] == b["bytes"] and new(a, "1") == new(b, "1"), "unmatched lookup"
        )
        return (ir(a) - ir(b)) / sum(r["object_hits"] for r in b["blocks"]["1"])

    widths = [4, 24]
    start, member = line(*(creation(w, "1", ir) for w in widths))
    keys = contrast(read(HERE / "vocab.json"))
    unit = dict(
        new=start,
        member=member,
        key=median([keys[str(w)] for w in widths]),
        block=read(BASE / "model.json")["arena"]["rows"]["ir_per_block"],
        miss=median(map(miss, widths)),
        lookup=median(map(lookup, widths)),
    )
    check(min(unit.values()) > 0, "nonpositive contrast")
    stable = [f"stream-{w}-{v}" for w in (6, 16) for v in ("text", "int", "real")] + [
        f"path-{w}-stable" for w in widths
    ]
    lookup_names = [f"path-{w}-lookup" for w in widths]
    probes = (
        stable
        + lookup_names
        + [
            f"path-{w}-{v}"
            for w in widths
            for v in ("build", "alt", "repeat", "permute")
        ]
    )
    rates = {}
    native = {}
    for p in P:

        def service(c, p=p):
            return measure(c, "rows", p, "work")

        obj, mem = line(*(creation(w, p, service) for w in widths))
        check(min(obj, mem) > 0, "unidentified insertion rate")

        def normalized(key, p=p, obj=obj, mem=mem, service=service):
            c = controls[key]
            rest = ir(c) - sum(fixed(b, unit) for b in c["blocks"]["1"])
            blocks = c["blocks"][p]
            fresh = sum(b["objects"] * obj + b["new_members"] * mem for b in blocks)
            work = rest + sum(
                fixed(b, unit)
                - unit["new"] * b["objects"]
                - unit["member"] * b["new_members"]
                for b in blocks
            )
            return (service(c) - fresh) / work

        native[p] = {k: normalized(k) for k in stable + lookup_names}
        rates[p] = dict(
            obj=obj,
            member=mem,
            stable=median(native[p][k] for k in stable),
            lookup=median(native[p][k] for k in lookup_names),
            # phase::rows encloses only the indexed collect. Computing block_len
            # precedes the marker. RowStates::new is inside each task.
            outside=0,
            discarded_gap_minus_overhead=median(
                measure(controls[n], "rows", p, "gap")
                - overhead(controls[n], "rows", p)
                for n in probes
            ),
        )
    check(min(min(x.values()) for x in native.values()) > 0, "invalid stream price")
    # Keep the variability of payload costs even for repeated objects.
    dispersion = robust(
        math.log(native["1"][k] / rates["1"]["stable" if k in stable else "lookup"])
        for k in native["1"]
    )
    sd = {
        p: robust(
            math.log(v / native["1"][k] / (rates[p]["stable"] / rates["1"]["stable"]))
            for k, v in native[p].items()
        )
        for p in P
    }
    return dict(
        unit=unit,
        rates=rates,
        controls=probes,
        dispersion=dispersion,
        stretch_dispersion=sd,
    )


def charge(blocks, weights, stream, book, p):
    units = book["unit"]
    rates = book["rates"][p]
    ir = 0
    tasks = []
    for b, w in zip(blocks, weights, strict=True):
        cost = fixed(b, units) + w * stream
        ir += cost
        rem = cost - (units["new"] * b["objects"] + units["member"] * b["new_members"])
        fraction = b["object_hits"] / b["object_visits"]
        ns = rem * (fraction * rates["stable"] + (1 - fraction) * rates["lookup"])
        tasks.append(
            ns + rates["obj"] * b["objects"] + rates["member"] * b["new_members"]
        )
    return ir, tasks


def stage(blocks, weights, stream, alt, book):
    rates = book["rates"]
    costs, task = {}, {}
    for p in P:
        costs[p], task[p] = charge(blocks[p], weights[p], stream, book, p)
    other, _ = charge(blocks["1"], weights["1"], alt, book, "1")
    price = {k: book[k] for k in ("controls", "dispersion", "stretch_dispersion")}
    return component(
        costs,
        task,
        {p: rates[p]["outside"] for p in P},
        price | dict(group="flat"),
        abs(math.log(other / costs["1"])) / 2,
    )


def project(d, book):
    t = d["primary"]
    if d["reuse"] is None or t["spec"][2] != "default_ndjson":
        return None, None
    anchors, blocks = counter(t, d["reuse"])
    if not all(flat(b) for g in (*anchors, *blocks.values()) for b in g):
        return None, "unpriced object paths, retained 2.4 rows"
    stream = [
        (a["counts"]["rows"]["Ir"] - sum(fixed(b, book["unit"]) for b in g))
        / a["bytes"]
        for a, g in zip(t["samples"], anchors, strict=True)
    ]
    if min(stream) <= 0:
        return None, "unidentified stream, retained 2.4 rows"
    return stage(blocks, t["chunks"], stream[-1], stream[0], book), None
