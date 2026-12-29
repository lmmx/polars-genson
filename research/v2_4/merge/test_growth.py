import copy
import json
import unittest

from .calibrate import calibrate
from .census import HERE
from .growth import PRICES, grow, merge_work, parallel_fraction
from .test_census import example


def data(study):
    return json.loads((HERE / f"receipts/{study}.json").read_text())["records"]


def frame(c, counts=None):
    return {"rows": c["rows"], "bytes": c["bytes"], "census": c, "counts": counts or {}}


class WorkTest(unittest.TestCase):
    def test_contrasts_replay(self):
        self.assertEqual(calibrate(), json.loads(PRICES.read_text()))
        for row in data("primitives").values():
            self.assertGreater(merge_work(row["census"]), 0)

    def test_missing_and_mislabelled(self):
        high = frame(example(), {"merge": {"Ir": 25}})
        for missing in ({}, {"merge": {"Ir": 0}}, {"merge": {"Ir": -1}}):
            with self.assertRaisesRegex(ValueError, "missing"):
                grow("merge", frame(example(), missing), high, high)
        wrong = copy.deepcopy(high)
        wrong["bytes"] += 1
        with self.assertRaisesRegex(ValueError, "mismatch"):
            grow("merge", high, high, wrong)
        with self.assertRaisesRegex(ValueError, "unsupported"):
            grow("rows", high, high, high)
        self.assertEqual(grow("merge", high, high, high), 25.0)

    def test_actual_bypass_only(self):
        c = example()
        c.update(route="sequential", admitted=0, processed=c["rows"], property_groups=[])
        for key in ("merge", "parallel"):
            c[key] = dict.fromkeys(c[key], 0)
        anchor = frame(c)
        self.assertEqual(grow("merge", anchor, anchor, anchor), 0)
        self.assertEqual(parallel_fraction(c), 0)
        with self.assertRaisesRegex(ValueError, "unexpected merge"):
            grow("merge", anchor, frame(c, {"merge": {"Ir": 12}}), anchor)

    def test_ladder(self):
        # A regression check on an opened reserve, never a validation split.
        rows = data("r30")
        old = json.loads((HERE.parents[1] / "v2_3/results/r30_claims.json").read_text())
        low, high = [{**s, "census": rows[str(s["rows"])]["census"]} for s in old["samples"]]
        x = frame(rows["2699"]["census"])
        result = grow("merge", low, high, x)
        self.assertLess(abs(result / rows["2699"]["Ir"]["merge"] - 1), 0.1)
        x["target_wall"] = 0
        high["sched"] = {"1": {"merge": {"span": float("inf")}}}
        self.assertEqual(grow("merge", low, high, x), result)
        self.assertTrue(0 < parallel_fraction(x["census"]) < 1)

    def test_equal_inputs_except_state_order(self):
        matched = data("matched")
        a, b = [matched[f"children_512_{i}"]["census"] for i in range(2)]
        for key in ("rows", "bytes", "distinct", "expanded", "route"):
            self.assertEqual(a[key], b[key])
        self.assertGreater(merge_work(b), 2 * merge_work(a))
        self.assertGreater(parallel_fraction(b), parallel_fraction(a))
        repeated = matched["roots_1"]["census"]
        self.assertGreater(merge_work(repeated), 0)
        self.assertEqual(parallel_fraction(repeated), 0)

    def test_forced(self):
        forced = data("matched")["force_nested"]["census"]
        self.assertEqual(forced["distinct"], 512)
        self.assertGreater(merge_work(forced), 0)
        with self.assertRaisesRegex(ValueError, "independent scheduling"):
            parallel_fraction(forced)


if __name__ == "__main__":
    unittest.main()
