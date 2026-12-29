"""Post-score sensitivity. Use frozen measurements only, never alter a verdict."""

from statistics import median
import math
from residuals import HERE, P, read, write, digest, RESULT, check
from evaluate import outside_band, METRICS
from scores import summary


def effect_components(score, c):
    key = "wall" + c["p"]
    a, b = [score["workloads"][c[k]] for k in ("base", "candidate")]
    # Change denominator first, then numerator. The shares depend on order.
    mid = 100 * (b["actual"][key] / a["pred"][key] - 1)
    return dict(
        base=c["base"],
        candidate=c["candidate"],
        p=c["p"],
        denominator_pp=mid - c["actual"],
        numerator_pp=c["pred"] - mid,
        ratio_error_pct=100 * ((100 + c["pred"]) / (100 + c["actual"]) - 1),
        block_range_pp=max(c["blocks"]) - min(c["blocks"]),
    )


def one(s):
    calls = s["observed"]
    variability = {
        p: summary(100 * v[p]["iqr_ms"] / v[p]["ms"] for v in calls.values()) for p in P
    }
    changes = {}
    sources = sorted(s["sources"])
    for k in METRICS:
        groups = [
            median(
                abs(r["error"][k])
                for name, r in s["workloads"].items()
                if not name.startswith(source + "/")
            )
            for source in sources
        ]
        changes[k] = dict(
            minimum=min(groups),
            maximum=max(groups),
            low=sum(r["error"][k] < 0 for r in s["workloads"].values()),
        )
    effects = [effect_components(s, c) for c in s["cells"]]
    for e, r in zip(effects, s["cells"], strict=True):
        check(
            math.isclose(
                e["denominator_pp"] + e["numerator_pp"], r["error_pp"], abs_tol=1e-9
            ),
            "effects",
        )
    by_mechanism = {}
    for k in s["paired"]["mechanisms"]:
        rows = [
            e for e, c in zip(effects, s["cells"], strict=True) if c["mechanism"] == k
        ]
        by_mechanism[k] = {
            f: summary(e[f] for e in rows)
            for f in (
                "ratio_error_pct",
                "denominator_pp",
                "numerator_pp",
                "block_range_pp",
            )
        }
    blocks = []
    for i in range(3):
        actions = [c for c in s["cells"] if c["decision"] != "ABSTAIN"]
        wrong = [c for c in actions if c["blocks"][i] * c["pred"] < 0]
        blocks.append(
            dict(
                chosen=len(actions),
                near=sum(not outside_band(c["blocks"][i]) for c in actions),
                wrong_sign=len(wrong),
                wrong_outside=sum(outside_band(c["blocks"][i]) for c in wrong),
                delta_error=summary(c["pred"] - c["blocks"][i] for c in s["cells"]),
            )
        )
    return dict(
        variability=variability,
        leave_out_one_source=changes,
        effects=effects,
        mechanisms=by_mechanism,
        block_comparisons=blocks,
    )


def report():
    scores = read(RESULT)
    return dict(score=digest(RESULT), **{m: one(scores[m]) for m in ("v24", "v25")})


if __name__ == "__main__":
    path = HERE / "stability.json"
    if not path.exists():
        write(path, report())
    check(read(path) == report(), "different sensitivity analysis")
    print("sensitivity replayed")
