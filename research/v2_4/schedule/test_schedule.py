"""Receipt replay and adversarial accounting for the schedule interface."""

import copy
import math
import os
import random
import unittest
from pathlib import Path

if __package__:
    from . import account, calibrate, check_wake, price, project, summary
else:
    import account
    import calibrate
    import check_wake
    import price
    import project
    import summary

HERE = calibrate.HERE
M = summary.MEASUREMENTS
ANCHOR = Path(os.environ.get("CFAR_SCHEDULE_ANCHOR", summary.ANCHOR))


class TestReceipts(unittest.TestCase):
    def test_fixed_waves_and_revision(self):
        raw = price.read(M / "scheduler.json")
        old = price.read(M / "prices.json")
        self.assertEqual(calibrate.calibrate(raw), old)
        self.assertEqual(
            list(calibrate.check_granularity(raw, old)),
            price.read(M / "granularity.json"),
        )
        revised = price.compute(M)
        self.assertEqual(revised, price.read(HERE / "prices.json"))
        pred = check_wake.forecasts(old, revised)
        self.assertEqual(pred, price.read(M / "verification.json"))
        self.assertEqual(len(pred), 108)
        score = check_wake.score(pred, price.read(M / "verification_actual.json.gz"))
        self.assertEqual(score, price.read(M / "verification_scores.json"))
        multi = score["median_absolute_pct"]["multi"]
        self.assertLess(multi["revised"], multi["initial"])

    def test_gap_overshoot_is_an_error(self):
        raw = price.read(M / "scheduler.json")
        raw["waves"]["4"][0][-1] = 2**64 - 10
        with self.assertRaisesRegex(ValueError, "impossible wave"):
            calibrate.calibrate(raw)

    def test_all_diagnostic_calls(self):
        self.assertEqual(summary.compute(ANCHOR), price.read(M / "summary.json"))

    def test_incomplete_schedule(self):
        samples = price.read(M / "calls.json.gz")["samples"]
        anchor = next(s for s in samples if s["case"] == "r30" and s["clock"] == 1)
        obs = account.inventory(anchor, 2699, 100)
        self.assertEqual(obs["empty"], 1)
        self.assertEqual(obs["force_tasks"], 148)
        self.assertIsNone(obs["force_cpu"])
        for stage in ("force", "parse", "merge", "fork"):
            candidate = copy.deepcopy(anchor)
            for worker in candidate["events"]:
                drop = next(
                    (
                        e
                        for e in worker
                        if e[0] == stage and (stage != "fork" or e[2] == 0)
                    ),
                    None,
                )
                if drop is not None:
                    worker.remove(drop)
                    break
            with self.subTest(stage=stage), self.assertRaises(ValueError):
                account.inventory(candidate, 2699, 100)

    def test_worker_occupancy_and_nested_tasks(self):
        tasks = [
            (1, 11, 0, 1, 0, 101, 109),
            (3, 8, 1, 1, 0, 102, 106),
            (8, 17, 2, 1, 1, 301, 308),
        ]
        occ = account.occupancy(tasks, 2)
        self.assertEqual(occ["work"], 19)
        self.assertEqual(occ["busy"], 16)
        self.assertEqual(occ["nested"], 5)
        self.assertEqual(occ["cpu"], 15)
        self.assertEqual(occ["capacity_loss"], 13)


class TestProjection(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.prices = price.read(HERE / "prices.json")

    def test_conserve_capacity(self):
        rng = random.Random(20261229)
        for p in calibrate.THREADS:
            for n in (1, 2, 3, 4, 7, 13, 20, 100, 501):
                groups = [[rng.randrange(1, 100) for _ in range(n)] for _ in range(3)]
                for ns in (0, 500, 27_000, 32_000_000):
                    result = project.fork(groups, ns, p, self.prices, 1.25)
                    self.assertEqual(result["tasks"], 3 * n)
                    self.assertAlmostEqual(result["service_ns"], ns * 1.25)
                    self.assertAlmostEqual(
                        result["ns"], result["task_ns"] + result["overhead_ns"]
                    )
                    self.assertAlmostEqual(
                        result["ns"] * p, result["service_ns"] + result["idle_ns"]
                    )
                    for lower, upper in (
                        ("ideal_ns", "lower_ns"),
                        ("lower_ns", "task_ns"),
                        ("task_ns", "ns"),
                    ):
                        self.assertLessEqual(result[lower], result[upper] + 1e-6)
                    self.assertLessEqual(result["off_worker_items"], result["tasks"])

    def test_structural_zero_and_empty_collect(self):
        self.assertEqual(project.fork([], 0, 4, self.prices)["ns"], 0)
        self.assertGreater(project.fork([[]], 0, 4, self.prices)["ns"], 0)
        for groups in (None, [None], [], [[]], [[0]], [[-1]], [[math.nan]]):
            with self.assertRaises(ValueError):
                project.fork(groups, 10, 4, self.prices)

    def test_barriers_and_activation(self):
        grouped = project.fork([[1]] * 8, 800_000, 4, self.prices)
        packed = project.fork([[1] * 8], 800_000, 4, self.prices)
        self.assertEqual(grouped["lower_ns"], 800_000)
        self.assertEqual(packed["lower_ns"], 200_000)
        self.assertGreater(grouped["ns"], packed["ns"])
        self.assertEqual(project.remote_drop(8, grouped, 4, self.prices), 0)
        self.assertGreater(project.remote_drop(8, packed, 4, self.prices), 0)
        with self.assertRaises(ValueError):
            project.remote_drop(9, packed, 4, self.prices)
        # A first item short enough to finish before a thief arrives.
        self.assertEqual(project._simulate([10, 10], 2, [0, 99], 1), (21, 1, 20, 0))

    def test_prices_fail_closed(self):
        for mod in ("version", "arrivals", "negative"):
            data = copy.deepcopy(self.prices)
            key = "4-16000-0-0"
            if mod == "version":
                data["version"] = "unversioned"
            if mod == "arrivals":
                data["activation"]["table"]["4"][key][0].pop()
            if mod == "negative":
                data["activation"]["table"]["4"][key][1] = -1
            with self.assertRaises(ValueError):
                project.fork([[1] * 4], 64_000, 4, data, prior_ns=0)

    def test_pool_setup_and_unrelated_arms_excluded(self):
        changed = copy.deepcopy(self.prices)
        changed["startup"] = changed["dispatch_ns"] = None
        args = ([[1, 2, 1]], 75_000, 4)
        self.assertEqual(project.fork(*args, changed), project.fork(*args, self.prices))


if __name__ == "__main__":
    unittest.main()
