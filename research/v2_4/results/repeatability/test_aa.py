"""Synthetic checks. These do not read the A/A observations or launch the drivers."""

import copy
import math
import unittest
from collections import Counter
from pathlib import Path
from tempfile import TemporaryDirectory

import numpy as np
from scipy.stats import t, ttest_ind, ttest_rel

from capture import check_proc
from design import (
    ARM_RUNS,
    EPOCH,
    HOLD,
    SEEDS,
    SIZE,
    STAGES,
    WARMUP,
    P,
    inventory,
    schedule,
)
from precision import (
    ALPHA,
    DELTA,
    POWER,
    budgets,
    contrasts,
    detect,
    radii,
    readout,
    sampling,
    summary_rows,
)
from study import write
from variance import component_wall, decompose, inspect


class Plan(unittest.TestCase):
    def test_identity(self):
        self.assertTrue(set(SIZE).isdisjoint(HOLD))
        self.assertEqual(set(inventory()), set(SIZE + HOLD))

    def test_counts_and_orders(self):
        for phase in SEEDS:
            nested = phase == "nested"
            names = HOLD if phase == "confirmation" else SIZE
            plan = schedule(phase)
            self.assertEqual(plan, schedule(phase))
            for index, deck in enumerate(plan):
                self.assertEqual(len(deck), 144 if nested else 108)
                ctr = Counter()
                layouts = Counter()
                for name, p, mode, arm, r, traced, spec in deck:
                    self.assertIn(name, names)
                    self.assertIn(p, P)
                    self.assertEqual(r // 4, index)
                    self.assertFalse(traced and not nested)
                    self.assertEqual(len(spec), 3 if nested else 1)
                    ctr[name, p, mode, arm, traced, r] += 1
                    for pool, (a, order) in enumerate(spec):
                        if mode == "fresh":
                            self.assertEqual(order, "0" * 12)
                            continue
                        qs = [order[i : i + 4] for i in range(0, len(order), 4)]
                        self.assertEqual(sorted(qs[:2]), ["0110", "1001"])
                        self.assertEqual(sorted(qs[2:]), ["0110"] * 2 + ["1001"] * 2)
                        layouts[name, p, traced, pool, a, int(order[8]) ^ a] += 1
                self.assertEqual(set(ctr.values()), {1})
                self.assertEqual(set(layouts.values()), {1})
                self.assertEqual(len(layouts), 9 * 4 * (6 if nested else 1))

    def test_no_overwrite(self):
        with TemporaryDirectory() as d:
            f = Path(d) / "evidence"
            write(f, {})
            with self.assertRaises(FileExistsError):
                write(f, {})


class Estimator(unittest.TestCase):
    def setUp(self):
        self.rng = np.random.default_rng(971821)
        self.x = self.rng.normal(0, [0.1, 0.2], size=(64, 2))

    def test_welch_and_pair(self):
        a, b = self.x.T
        for mode, res in [
            ("fresh", ttest_ind(b, a, equal_var=False)),
            ("warm", ttest_rel(b, a)),
        ]:
            stats = sampling(self.x, mode)
            self.assertAlmostEqual(stats[1], res.df)
            self.assertAlmostEqual(
                res.statistic, contrasts(self.x).mean() * 8 / stats[0]
            )
            rad = radii(stats, 64, ALPHA)
            self.assertAlmostEqual(
                rad[0], res.confidence_interval().high - contrasts(self.x).mean()
            )
            self.assertEqual(rad[-1], max(rad[0:2]))

    def test_fresh_ignores_arbitrary_index(self):
        y = self.x.copy()
        y[:, 1] = y[:, 1].reshape(-1, EPOCH)[:, ::-1].flatten()
        np.testing.assert_allclose(
            radii(sampling(y, "fresh"), 64, ALPHA),
            radii(sampling(self.x, "fresh"), 64, ALPHA),
        )
        self.assertNotAlmostEqual(sampling(y, "warm")[0], sampling(self.x, "warm")[0])

    def test_shared_drift_cancels_only_when_paired(self):
        y = self.x + self.rng.normal(0, 1, size=(64, 1))
        self.assertAlmostEqual(sampling(y, "warm")[0], sampling(self.x, "warm")[0])
        self.assertGreater(sampling(y, "fresh")[0], 4 * sampling(self.x, "fresh")[0])

    def test_temporal_guard(self):
        x = self.x.copy()
        x[:, 1] += np.repeat(np.arange(16) % 2, 4)
        small, big, actual = radii(sampling(x, "fresh"), 64, ALPHA)
        self.assertGreater(big, small)
        self.assertEqual(actual, big)

    def test_median_and_orientation(self):
        mode = "warm"
        spec = [1, "01101001" * 3]
        calls = []
        for i, q in enumerate(spec[1]):
            wall = 999 if i < 8 else (3 if q == "1" else 5)
            calls.append((int(q), i * 1000, i * 1000 + wall, 4, "schema"))
        job = [SIZE[0], 2, mode, "AB", 0, False, [spec]]
        records = [(job, [[[], calls, []]])]
        values, cpu, first, slot = summary_rows(records, SIZE[0], 2, mode, 1)
        self.assertEqual(values.shape, (1, 2, ARM_RUNS))
        np.testing.assert_array_equal(values[0], [[3] * 8, [5] * 8])
        self.assertTrue((first == 999).all() and (cpu == 4).all() and slot[0] == 1)
        self.assertEqual(WARMUP, 4)
        with self.assertRaises(ValueError):
            summary_rows(records * 2, SIZE[0], 2, mode, 1)

    def test_power_and_width(self):
        target = budgets(0.25, 0.12)
        for k, sd, divisor in [("detect80_unit", 0.25, 1), ("detect80_epoch", 0.12, 4)]:
            n = target[k]
            self.assertGreaterEqual(detect(n, sd, n // divisor - 1), POWER)
            self.assertLess(detect(n - 4, sd, (n - 4) // divisor - 1), POWER)
        n = target["half95"]
        self.assertLessEqual(
            max(0.25 * t.ppf(0.975, n - 1), 0.12 * t.ppf(0.975, n // 4 - 1))
            / math.sqrt(n),
            DELTA,
        )
        self.assertLess(target["half95"], target["family_half95"])

    def test_odd_epoch_prefix(self):
        r = readout(np.exp(self.rng.normal(0, 0.08, (20, 2, 8))), "warm", 981)
        self.assertEqual(r["n"], 20)
        self.assertIsNone(r["stress"]["merged_epoch_95"])
        self.assertEqual(r["df_epoch"], 4)
        self.assertEqual(len(r["family_95"]), 2)

    def test_verdict_and_sign(self):
        q = self.rng.normal(size=(64, 2, 8)) * 0.01
        # A symmetric workload with a small, nonconstant, centered contrast.
        q[:, 1] -= contrasts(np.log(np.median(np.exp(q), axis=-1))).mean()
        a = readout(np.exp(q), "warm", 44)
        self.assertTrue(a["adequate"])
        self.assertAlmostEqual(a["pct"], 0.0)
        q[:, 1] += math.log(1.07)
        b = readout(np.exp(q), "warm", 44)
        self.assertFalse(b["adequate"])
        self.assertAlmostEqual(b["pct"], 7.0)
        self.assertAlmostEqual(
            a["bootstrap"]["power_plus"], b["bootstrap"]["power_plus"]
        )
        z = readout(np.exp(self.rng.normal(0, 1.1, (64, 2, 8))), "fresh", 44)
        self.assertFalse(z["gates"]["power"])


class Observation(unittest.TestCase):
    def test_ownership_and_missing_stages(self):
        calls = [[0, 0, 100, 48, "abc"]]
        phases = [
            [s, 0, 0, a, b, a, b]
            for s, (a, b) in zip(
                STAGES,
                [(1, 50), (51, 54), (55, 59), (60, 62), (65, 72), (75, 80)],
                strict=True,
            )
        ]
        blocks = [
            ["parse", i, 4, 4 + i * 10, 10 + i * 10, 4 + i * 10, 9 + i * 10]
            for i in range(4)
        ]
        events = [blocks + phases]
        cpu, wall, parts, workers = inspect(calls, events, 16, 1)[0]
        self.assertEqual(workers, 1)
        self.assertEqual(cpu, [5] * 4)
        self.assertEqual(wall, [6] * 4)
        self.assertEqual(parts, [20.0, 4.0, 25.0, 51])
        for error in [
            blocks + phases[:-1],
            blocks[:-1] + phases,
            blocks + [blocks[1]] + phases,
            blocks[:2] * 2 + phases,
        ]:
            with self.assertRaises(ValueError):
                inspect(calls, [error], 16, 1)

    def test_bad_output_or_pool(self):
        job = ["z", 1, "fresh", "A", 0, False, [[0, "0"]] * 2]
        f = {"schema": "aa", "bytes": 18, "rows": 9}
        record = {
            "pid": 1,
            "threads": 1,
            "traced": False,
            "copies": 1,
            "sizes": [9, 18],
            "pools": [
                [[[0, i]], [[0, 10 * i, 10 * i + 8, 1, "aa"]], []] for i in (1, 2)
            ],
        }
        check_proc(job, record, f)
        r = copy.deepcopy(record)
        r["pools"][1][0][0][1] = 1
        with self.assertRaises(ValueError):
            check_proc(job, r, f)
        record["pools"][0][1][0][-1] = "zz"
        with self.assertRaises(ValueError):
            check_proc(job, record, f)

    def test_balanced_moments(self):
        x = np.array([[[1, 3], [2, 4]], [[5, 7], [6, 8]]])
        d = decompose(x, ["process", "pool", "call"])
        self.assertEqual(d["mean_squares"], {"process": 32.0, "pool": 1.0, "call": 2.0})
        # Do not truncate a negative component.
        self.assertEqual(
            d["components_log2"], {"process": 7.75, "pool": -0.5, "call": 2.0}
        )

    def test_task_shape_removed(self):
        x = np.random.default_rng(1).normal(size=(12, 3, 8, 16))
        levels = ["process", "pool", "call", "task"]
        a = decompose(x, levels)
        b = decompose(x + np.arange(16)[None, None, None, :], levels)
        for k in levels:
            self.assertAlmostEqual(a["components_log2"][k], b["components_log2"][k])
        self.assertAlmostEqual(sum(a["ss_pct"].values()), 100.0)
        self.assertAlmostEqual(a["components_log2"]["task"], 1.0, delta=0.08)

    def test_additive_covariance(self):
        x = [[2 * i, -i, i, 1] for i in range(1, 6)]
        parts = component_wall(x)
        self.assertAlmostEqual(parts["within_task_gap"]["cov_share_pct"], -50.0)
        self.assertAlmostEqual(sum(d["cov_share_pct"] for d in parts.values()), 100.0)


if __name__ == "__main__":
    unittest.main()
