"""Read-only checks on controls and the effect of within-pair order."""

from statistics import median
import random
from context_c import P, B, check, read
import key_order
from evidence import checked, OLD, EVENTS


def validate_control(data):
    drivers = read(B / "freeze_b.json")["binaries"]
    check(
        data["rec"] == drivers["inventory_driver"]
        and data["count"] == drivers["reuse_census"],
        "price driver",
    )
    for c in data["cases"]:
        order = [[p, v] for p in P for v in (True, False) * 6]
        random.Random(991900 + 10 * c["width"] + c["length"]).shuffle(order)
        check(c["order"] == order, "different arm order")
        for a in c["arms"].values():
            obs = a["counts"]
            check(
                sum(n["Ir"] for n in obs["counts"].values()) == obs["total_ir"]
                and obs["visits"]["rows"] == 1,
                "row counter",
            )
            check(
                set(a["blocks"]) == set(a["runs"]) == set(a["inventory"]) == set(P),
                "missing control pool",
            )
            for p in P:
                b = a["blocks"][p]
                checked(
                    [{k: z[k] for k in OLD} for z in b],
                    [{k: z[k] for k in EVENTS} for z in b],
                )
                check(
                    len(b) == 4 * int(p)
                    and {k: sum(z[k] for z in b) for k in OLD | EVENTS}
                    == a["inventory"][p]
                    and sum(z["rows"] for z in b) == obs["rows"],
                    "wrong block accounting",
                )
                check(len(a["runs"][p]) == 12, "missing processes")
                for r in a["runs"][p]:
                    check(
                        r["weight"] == obs["bytes"]
                        and r["visits"] == 1
                        and r["tasks"] == len(b)
                        and 0 < r["workers"] <= int(p)
                        and 0 <= r["gap"] < r["span"]
                        and r["span"] - r["gap"]
                        <= r["work"]
                        <= int(p) * (r["span"] - r["gap"]),
                        "wrong task service",
                    )


def arm_order():
    data = read(key_order.RAW)
    validate_control(data)
    reference = key_order.analyze(data)
    summary = {}
    for first in (True, False):
        by_condition = {}
        for c in data["cases"]:
            a, b = c["arms"]["static"], c["arms"]["rotate"]
            for p in P:
                hits = a["inventory"][p]["key_hits"] - b["inventory"][p]["key_hits"]
                arms = [flag for pool, flag in c["order"] if pool == p]
                diff = [
                    (r["work"] - l["work"]) / hits
                    for l, r, flag in zip(a["runs"][p], b["runs"][p], arms, strict=True)
                    if flag == first
                ]
                check(len(diff) == 6, "bad order")
                by_condition[c["width"], c["length"], p] = median(diff)
        group = {}
        for g in ("width", "burst"):
            for p in P:
                original = []
                revised = []
                for x in reference["points"]:
                    if x["set"] == g and x["p"] == p:
                        target = by_condition[x["w"], x["length"], p]
                        est = median(by_condition[w, x["length"], p] for w in (5, 23))
                        original.append(abs(target - x["expected"]))
                        revised.append(abs(target - est))
                group[g + "-" + p] = [median(original), median(revised)]
        summary["static_first" if first else "rotate_first"] = group
    return summary


if __name__ == "__main__":
    print(arm_order())
