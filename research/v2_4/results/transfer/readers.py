"""Measure setup, decoding and residual group costs on matched physical inputs."""

import math
import re
from statistics import median
from shared import P, HERE, read, check
from kernels import token, measure, component, robust
from ordered import decode, DEST

K = "parquet_read"
TRAIN = ("small", "bulk", "wide")
LAYOUTS = ("flat", "plain", "four", "many", "dense", "plainmany", "pages")


def shapes(series):
    return [f"reader-{s}-{l}" for s in series for l in LAYOUTS]


def setup():
    raw = read(HERE / "intervention.json")["results"]
    check(
        set(raw)
        == {"reader-bulk-" + s for s in ("many", "plainmany", "dense", "pages")},
        "intervention roster",
    )
    samples = {p: [] for p in P}
    hashes = {}
    for name, run in raw.items():
        check(
            run["file"] == read(HERE / ("controls/" + name + ".json"))["sha256"]
            and set(run["hashes"]) == set(run["series"]) == set(P)
            and all(
                re.fullmatch("[a-f0-9]{16}", v)
                and int(v, 16) > 0
                and hashes.setdefault(k, v) == v
                for k, v in run["hashes"].items()
            ),
            "intervention mismatch",
        )
        for p, fanout in run["series"].items():
            check(set(fanout) == {"1", "4", "8", "16"}, "missing treatment")
            for n, records in fanout.items():
                check(
                    len(records) == 7
                    and all(
                        0 < r["readers"] == int(n)
                        and r["read_parts"] == r["tasks"] == (0 if n == "1" else int(n))
                        and min(r["body"], r["prep"]) > 0
                        and 0 < r["body"] + r["prep"] <= (r["work"] or r["span"])
                        for r in records
                    ),
                    "reader accounting",
                )
                samples[p].append(median(r["prep"] / r["readers"] for r in records))
    return {p: median(values) for p, values in samples.items()}


def price(controls, series=TRAIN):
    init = setup()
    names = shapes(series)

    def get(s, l):
        return controls[f"reader-{s}-{l}"]

    times = decode(read(DEST), controls)

    def ordered(s, l, p):
        return times[f"reader-{s}-{l}"][p]

    def g(c):
        return len(c["physical"]["groups"])

    def ir(c):
        return c["counts"][K]["Ir"]

    meta = {}
    for p in P:
        marginal = median(
            (ordered(s, "dense", p) - ordered(s, "four", p))
            / (g(get(s, "dense")) - g(get(s, "four")))
            for s in series
        )
        check(marginal > 0, "unidentified metadata group marginal")
        group = marginal
        fixed = median(
            ordered(s, l, p) - (g(get(s, l)) - 1) * group
            for s in series
            for l in ("four", "pages", "many", "plainmany")
        )
        check(fixed > 0, "unidentified metadata")
        meta[p] = dict(fixed=fixed, group=group)

    def body(c, p="1"):
        readers = c["sched"][p]["read_parts"]
        service = (
            measure(c, K, p, "work")
            if readers
            else measure(c, K, p, "span") - meta[p]["fixed"]
        )
        cost = service - init[p] * max(1, readers)
        check(cost > 0, "unidentified body")
        return cost

    result = {}
    for codec, base, others, unit in (
        ("ZSTD", "flat", ("dense", "many"), ir),
        ("UNCOMPRESSED", "plain", ("plainmany",), lambda c: c["bytes"]),
    ):
        base_controls = [get(s, base) for s in series]
        rate = median(body(c) / unit(c) for c in base_controls)
        contrasts = []
        for s in series:
            a = get(s, base)
            for l in others:
                b = get(s, l)
                check(
                    a["bytes"] == b["bytes"] and a["rows"] == b["rows"],
                    "different payload",
                )
                contrasts.append(
                    (body(b) - body(a) - rate * (unit(b) - unit(a))) / (g(b) - g(a))
                )
        extra = median(contrasts)
        check(extra > 0, "unidentified group marginal")
        data = [
            controls[k]
            for k in names
            if controls[k]["physical"]["groups"][0]["codec"] == codec
        ]
        split = [c for c in data if c["sched"]["1"]["read_parts"]]
        stretch = {p: median(body(c, p) / body(c) for c in split) for p in P}
        result[codec] = dict(
            rate=rate,
            extra=extra,
            stretch=stretch,
            unit="Ir" if codec == "ZSTD" else "bytes",
            controls=sorted(k for k in names if controls[k] in data),
            dispersion=0.0,
            stretch_dispersion=dict.fromkeys(P, 0.0),
        )
    return dict(setup=init, metadata=meta, codecs=result)


def project(s, sched, ir, book):
    codecs = {g["codec"] for g in s["groups"]}
    check(
        len(codecs) == 1 and next(iter(codecs)) in book["codecs"],
        "unpriced codec combination",
    )
    codec = next(iter(codecs))
    rate = book["codecs"][codec]
    outside = {}
    task = {}
    n = len(s["groups"])
    for p, readers in s["readers"].items():
        md = book["metadata"][p]
        outside[p] = md["fixed"] + (n - 1) * md["group"]
        total = sum(r["bytes"] for r in readers)
        touches = sum(r["groups"] for r in readers)
        base = (ir if rate["unit"] == "Ir" else total) * rate["rate"]
        extra = rate["extra"] * (n - 1)
        if not sched[p]["read_parts"]:
            check(len(readers) == 1, "phantom split")
            outside[p] += book["setup"][p] + base + extra
            task[p] = []
        else:
            task[p] = [
                book["setup"][p]
                + rate["stretch"][p]
                * (base * r["bytes"] / total + extra * r["groups"] / touches)
                for r in readers
            ]
    tariff = {k: rate[k] for k in ("controls", "dispersion", "stretch_dispersion")}
    return component(
        dict.fromkeys(P, ir), task, outside, tariff | dict(group=codec + "-" + token(s))
    )


def derive(controls):
    book = price(controls)
    # Do not depend on a single shape for the service or overlap error.
    # Re-price without each population. The setup microprobe is shared.
    errors = {k: {p: [] for p in P} for k in book["codecs"]}
    post = {p: [] for p in P}
    for omitted in TRAIN:
        reduced = price(controls, [x for x in TRAIN if x != omitted])
        for key in shapes([omitted]):
            c = controls[key]
            codec = c["physical"]["groups"][0]["codec"]
            d = project(c["physical"], c["sched"], c["counts"][K]["Ir"], reduced)
            for p in P:
                errors[codec][p].append(math.log(d["ns"][p] / measure(c, K, p, "span")))
        for p in P:
            # Identical logical inputs, different record batches and worker
            # readiness. Retain downstream stage uncertainty across layouts.
            times = [
                sum(
                    measure(controls[key], stage, p, "span")
                    for stage in ("decode", "conform", "drop")
                )
                for key in shapes([omitted])
            ]
            post[p].extend(math.log(v / median(times)) for v in times)
    for codec, bank in errors.items():
        rate = book["codecs"][codec]
        rate["dispersion"] = robust(bank["1"])
        rate["stretch_dispersion"] = {
            p: robust(x - y for x, y in zip(bank[p], bank["1"], strict=True)) for p in P
        }
    book["downstream"] = {p: robust(v) for p, v in post.items()}
    return book
