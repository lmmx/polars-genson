"""Score every prediction before conditioning on noise or decisions."""

import math
from statistics import median


def summary(values):
    values = list(values)
    a = sorted(map(abs, values))
    if not a:
        return {"n": 0}

    def quantile(q):
        i = q * (len(a) - 1)
        return a[int(i)] + (i - int(i)) * (a[math.ceil(i)] - a[int(i)])

    return dict(
        n=len(a),
        median=median(a),
        p75=quantile(0.75),
        p90=quantile(0.90),
        max=max(a),
        signed_median=median(values),
    )


def errors(pred, measured):
    ratios = {p: pred[p] / measured[p] for p in ("1", "2", "4")}
    return {
        **{"wall" + p: 100 * (r - 1) for p, r in ratios.items()},
        **{"scale" + p: 100 * (ratios[p] / ratios["1"] - 1) for p in ("2", "4")},
    }


def pair_summary(cells, band):
    outside = [r for r in cells if abs(r["actual"]) > band]

    def sign(r):
        return r["pred"] * r["actual"] > 0

    def counts(group):
        taken = [r for r in group if r["decision"] in ("GO", "STOP")]
        return dict(
            n=len(group),
            raw_sign_ok=sum(map(sign, group)),
            decided=len(taken),
            abstained=len(group) - len(taken),
            parity=sum(r["parity"] for r in group),
            coverage=len(taken) / len(group) if group else None,
            correct=sum(map(sign, taken)),
            conditional_accuracy=sum(map(sign, taken)) / len(taken) if taken else None,
            false_go=sum(r["decision"] == "GO" and r["actual"] > 0 for r in taken),
            false_stop=sum(r["decision"] == "STOP" and r["actual"] < 0 for r in taken),
        )

    return dict(
        delta_error_pp=summary(r["pred"] - r["actual"] for r in cells),
        all=counts(cells),
        outside=counts(outside),
    )


def historical(directory):
    import json

    doc = json.loads((directory / "val_v2_2_mechanisms.json").read_text())
    return pair_summary(
        [
            dict(
                pred=r["pred_delta_pct"],
                actual=r["act_delta_pct"],
                decision=r["decision"].split()[0],
                parity=r["exact_refinement_hash_eq"],
            )
            for m in doc["mechanisms"]
            for r in m["by_threads"].values()
        ],
        5,
    )
