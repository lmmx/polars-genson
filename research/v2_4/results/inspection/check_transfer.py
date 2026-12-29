"""Reproduce the post-score sensitivity statements without changing any gates."""

import gzip
import json
from statistics import median

from viewer import ROOT, read, require, same, signature

D = ROOT / "row_fork/validation"
TEST = ROOT / "paired_pool"
MODELS = ("v25", "duration", "v27")


def check_forks():
    scores = read(D / "score.json")
    forecast = read(D / "predictions.json")["arms"]
    controls = read(D / "measured.json")["cells"]

    def resample(cases, omit=-1):
        values = {}
        for name in cases:
            values[name] = {}
            for p in ("1", "4"):
                blocks = controls[name][p]["blocks_ms"]
                ms = median(
                    v for i, block in enumerate(blocks) if i != omit for v in block[3:]
                )
                values[name][p] = ms
                if omit == -1:
                    same(ms, scores["v27"]["observed"][name][p]["ms"])
        result = {}
        for m in MODELS:
            wall = []
            scale = []
            for name, obs in values.items():
                prediction = forecast[name][m]["ms"]
                ratio = prediction["4"] / obs["4"]
                wall.append(abs(100 * (ratio - 1)))
                scale.append(abs(100 * (ratio * obs["1"] / prediction["1"] - 1)))
            result[m] = [median(wall), median(scale)]
        return result

    def tests(out):
        a, b, c = [out[m] for m in MODELS]
        return c[0] < a[0], c[1] < a[1], c[1] < b[1]

    sources = sorted({k.split("/")[0] for k in forecast})
    eligible = set(scores["v27"]["replaced"])
    common = eligible & set(scores["duration"]["replaced"])
    long = {
        k for k in eligible if forecast[k]["v27"]["row_schedule"]["mean_ns"] > 64000
    }
    public = set(read(ROOT / "row_fork/split_d.json")["blobs"])
    subset = {"common": common, "long": long, "short": eligible - long}
    for desc, cases in subset.items():
        print(
            desc,
            len(cases),
            "public",
            sum(k.split("/")[0] in public for k in cases),
            resample(cases),
        )
    main = resample(forecast)
    for m in MODELS:
        for i, metric in enumerate(("wall4", "scale4")):
            same(main[m][i], scores[m]["overall"][metric]["median"])
    print("All", main)
    print("Late sensitivity by block")
    for i in range(3):
        values = resample(forecast, i)
        print(i + 1, values, tests(values))
    reversals = {}
    for src in sources:
        values = resample([n for n in forecast if not n.startswith(src + "/")])
        if not all(tests(values)):
            reversals[src] = tests(values)
    print("Leave-one-source reversals", reversals)
    for m in MODELS:
        rows = [c for c in scores[m]["cells"] if c["p"] == "4"]
        for group in sorted({c["mechanism"] for c in rows}) + ["public", "generated"]:
            selected = [
                c
                for c in rows
                if c["mechanism"] == group
                or ("public" if c["base"].split("/")[0] in public else "generated")
                == group
            ]
            print(
                m,
                group,
                len(selected),
                sum(abs(c["actual"]) > 5 + 1e-10 for c in selected),
                sum(c["decision"] != "ABSTAIN" for c in selected),
                round(median(abs(c["error_pp"]) for c in selected), 2),
                sum(
                    c["interval"][0] <= c["actual"] <= c["interval"][1]
                    for c in selected
                ),
            )


def check_aliases():
    f = TEST / "observations.json.gz"
    raw = json.loads(gzip.decompress(f.read_bytes()))
    score = read(TEST / "results.json")
    require(
        signature(f) == score["raw"] and raw["score"] == signature(D / "score.json"),
        "wrong data",
    )
    scoped = {(r["source"], r["p"], r["mode"]): r for r in score["cells"]}
    for mode in ("separate", "blocked", "mixed"):
        per_arm = [[] for _ in range(3)]
        for jobs in raw["plan"]:
            for src, _, p, study, layout, _, records in jobs:
                if (src, p, study) != ("parcel", "2", mode):
                    continue
                labels = [[] for _ in range(3)]
                for record in records:
                    for slot, wall, _, faults, _ in record["events"]:
                        labels[layout[slot]].append((wall, faults))
                for target, values in zip(per_arm, labels, strict=True):
                    require(len(values) == 15, "wrong count")
                    target.extend(values[3:])
        base, copy, variant = [median(t for t, _ in values) for values in per_arm]
        ins = scoped["parcel", "2", mode]
        same(100 * (variant / base - 1), ins["actual"]["pooled"])
        same(100 * (copy / base - 1), ins["copy"]["pooled"])
        print(
            mode,
            "parcel 2T change by denominator",
            100 * (variant / base - 1),
            100 * (variant / copy - 1),
            "calls with faults",
            [sum(n > 0 for _, n in group) for group in per_arm],
        )
    changes = [
        abs(obs["actual"]["pooled"] - scoped[k, p, "mixed"]["actual"]["pooled"])
        for (k, p, m), obs in scoped.items()
        if m == "separate"
    ]
    print(
        "Separate vs mixed absolute pp shift",
        median(changes),
        "over five",
        sum(v > 5 for v in changes),
    )


if __name__ == "__main__":
    check_forks()
    check_aliases()
