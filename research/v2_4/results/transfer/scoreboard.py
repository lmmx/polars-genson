"""Apply the locked metrics to split B, including source-balanced sensitivities."""

from statistics import median
from unittest.mock import patch

from shared import P, check
import evaluate
from scores import summary
from corpus_b import SPLIT, cases
from uncertainty import pair as prior_pair
from projector_b import pair as current_pair

MODELS = ("v23", "v24", "v25")


def actions(arms):
    decisions = {m: [] for m in MODELS}
    for mechanism, src, left, right in SPLIT["pairs"]:
        a, b = src + "/" + left, src + "/" + right
        for p in P:
            for m in MODELS:
                x, y = arms[a][m], arms[b][m]
                cell = (
                    current_pair(x, y, p)
                    if m == "v25"
                    else prior_pair(x, y, p, legacy=m == "v23")
                )
                decisions[m].append(
                    dict(mechanism=mechanism, base=a, candidate=b, p=p, **cell)
                )
    return decisions


def single(forecasts, raw, m):
    # The locked scorer only gives wall bounds to its second slot. Pass
    # each interval-bearing method in that slot without changing any values.
    slot = "v23" if m == "v23" else "v24"
    arms = {k: {slot: v[m]} for k, v in forecasts["arms"].items()}
    inputs = dict(arms=arms, pairs={slot: forecasts["pairs"][m]})
    check(
        all(
            SPLIT[k] == evaluate.SPLIT[k]
            for k in ("threads", "blocks", "runs", "skip", "band")
        ),
        "metric change",
    )
    with patch.multiple(evaluate, SPLIT=SPLIT, cases=cases):
        result = evaluate.score(inputs, raw, slot)
    records = result["workloads"]
    by_source = {
        s: evaluate.aggregates([r for k, r in records.items() if k.startswith(s + "/")])
        for s in SPLIT["workloads"]
    }
    mechanisms = result["paired"]["mechanisms"]
    result.update(
        sources=by_source,
        balanced={
            k: median(g[k]["median"] for g in by_source.values())
            for k in evaluate.METRICS
        },
        balanced_delta_pp=median(
            g["delta_error_pp"]["median"] for g in mechanisms.values()
        ),
    )
    for cell in result["cells"]:
        check(cell["decision"] == "ABSTAIN" or cell["parity"], "unmatched decision")
    return result


def evaluate_all(forecasts, raw):
    scores = {m: single(forecasts, raw, m) for m in MODELS}
    a, b = scores["v24"], scores["v25"]

    def tests(r):
        return {
            "public_wall1": r["by_source"]["public"]["wall1"]["median"],
            "row_groups_pp": r["paired"]["mechanisms"]["row groups"]["delta_error_pp"][
                "median"
            ],
        }

    prior, after = tests(a), tests(b)
    check(
        a["observed"] == b["observed"] == scores["v23"]["observed"],
        "different observations",
    )
    result = dict(
        v24=prior, v25=after, improvement={k: after[k] < prior[k] for k in after}
    )

    # Count individual improvements, ties and regressions without dropping
    # cells that changed action or failed parity.
    def summarize(errors):
        return dict(
            improved=sum(x < 0 for x in errors),
            unchanged=errors.count(0),
            regressed=sum(x > 0 for x in errors),
            shift=summary(errors),
        )

    result["changes"] = {
        metric: summarize(
            [
                abs(b["workloads"][k]["error"][metric]) - abs(r["error"][metric])
                for k, r in a["workloads"].items()
            ]
        )
        for metric in evaluate.METRICS
    }
    result["changes"]["delta"] = summarize(
        [
            abs(y["error_pp"]) - abs(x["error_pp"])
            for x, y in zip(a["cells"], b["cells"], strict=True)
        ]
    )
    return dict(test=result, **scores)
