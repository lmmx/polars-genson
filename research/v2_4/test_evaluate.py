import unittest
from evaluate import decide, pairs, reduce_runs, coverage
from scores import errors


class Decisions(unittest.TestCase):
    def test_boundary(self):
        for x in (0, 1, 5, 5.1, 30):
            self.assertEqual(decide(x, [min(5, x), 100]), "ABSTAIN")
            self.assertEqual(decide(-x, [-100, max(-5, -x)]), "ABSTAIN")
        self.assertEqual(decide(6, [5.00001, 7]), "STOP")
        self.assertEqual(decide(-6, [-7, -5.00001]), "GO")
        for interval in ([1, -1], [1, 3], [0, float("inf")]):
            with self.assertRaises(ValueError):
                decide(0, interval)

    def test_no_censoring(self):
        cs = [
            dict(
                mechanism="k",
                p="4",
                pred=x,
                actual=y,
                parity=True,
                interval=[x - 1, x + 1],
                decision=decide(x, [x - 1, x + 1]),
                unstable_band=False,
            )
            for x, y in [(0, 100), (20, 5), (-10, 20), (20, -9), (10, 9)]
        ]
        groups = pairs(cs)
        self.assertEqual(groups["ties"]["decided"], 1)
        self.assertEqual(groups["outside"]["abstained"], 1)
        self.assertEqual(groups["outside"]["conditional_accuracy"], 1 / 3)
        self.assertEqual(groups["outside"]["false_go"], 1)
        self.assertEqual(groups["outside"]["false_stop"], 1)
        self.assertEqual(groups["all"]["delta_error_pp"]["max"], 100)
        self.assertEqual(pairs([])["outside"]["conditional_accuracy"], None)

    def test_steady(self):
        x = [[100] * 3 + [v] * 8 for v in [2, 5, 8]]
        self.assertEqual(reduce_runs(x)["ms"], 5)
        x[-1][-1] = 0
        with self.assertRaises(ValueError):
            reduce_runs(x)
        with self.assertRaises(ValueError):
            reduce_runs(x[:2])

    def test_ratios(self):
        result = errors({"1": 2, "2": 1, "4": 1}, {"1": 4, "2": 2, "4": 1})
        self.assertEqual(result["scale2"], 0)
        self.assertEqual(result["scale4"], 100)
        self.assertEqual(coverage([(5, 6, [5, 7]), (4, 6, [5, 7])])["fraction"], 0.5)


class Guardrails(unittest.TestCase):
    def test_boundary_ratios(self):
        from evaluate import outside_band

        for n in (95, 105):
            self.assertFalse(outside_band(100 * (n / 100 - 1)))
        self.assertTrue(outside_band(-5.0000001))

    def test_hash_is_mandatory(self):
        from evaluate import parity_ok

        a = {"arrow_hash": "a" * 16}
        for v in [None, "0" * 16, "a", "g" * 16]:
            self.assertFalse(
                parity_ok(
                    dict(bare={"schema_hash": v}, recorder={"schema_hash": v}), False
                )
            )
        self.assertFalse(parity_ok(dict(bare=a, recorder=a), True))
        self.assertTrue(
            parity_ok(dict(bare=a, recorder=a, ipc="f" * 64, ipc_legacy="a" * 16), True)
        )
