"""Use only earlier inputs and test fixtures up to and including the lock."""

import json
import unittest
from copy import deepcopy
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from context_d import PRICE, B, P, read

# isort: split
import run_d as study
from population_d import SPEC, encode
from row_cost import baseline, loadings, pair, project, wrap

# isort: split
from merge.census import census
from schedule_loss import forecast
from shared import LOCAL


def sample():
    return wrap(read(B / "checks/path-12-permute.json"))


class Cost(unittest.TestCase):
    def test_axis_and_range(self):
        book = study.calibration()
        self.assertEqual(read(PRICE), book)
        for mode in ("duration", "fixed"):
            for point in book["table"]["4"][mode]["full"]:
                w = [point["mean_ns"]] * 16
                out, used = forecast(w, book, mode)
                self.assertTrue(used)
                self.assertAlmostEqual(out, point["slots_ns"])
            for w in ([1e6] * 15, [1e2] * 16, [1e9] * 16, [5e5] + [1e5] * 15):
                old, _ = forecast(w, book, "original")
                self.assertEqual(forecast(w, book, mode), (old, False))
            for w in ([], [1e5] * 15 + [0], [float("nan")] * 16):
                with self.assertRaises(ValueError):
                    forecast(w, book, mode)

    def test_tail_and_bound(self):
        book = read(PRICE)
        target = 500_000

        def charge(frac):
            v = target * 16 / (15 + frac)
            loss, used = forecast([v] * 15 + [v * frac], book, "fixed")
            self.assertTrue(used)
            self.assertGreaterEqual(4 * target + loss + 1e-6, max(v, v * frac))
            return loss

        self.assertAlmostEqual(charge(0.625), (charge(0.25) + charge(1)) / 2)
        self.assertAlmostEqual(charge(0.05), charge(0.25))
        self.assertGreater(charge(7), charge(1))

    def test_service_and_limits(self):
        a = sample()
        base = baseline(a["prior"])
        for mode in ("fixed", "duration"):
            v = project(a, mode)
            study.validate_change(base, v)
            info = v["row_schedule"]
            self.assertTrue(info["replaced"])
            stage = v["stages"]["rows"]["detail"]["4"]
            self.assertEqual(stage["task_ns_role"], "service/P")
            self.assertAlmostEqual(stage["service_ns"], sum(info["service_by_task_ns"]))
            self.assertAlmostEqual(
                stage["ns"] * 4, stage["service_ns"] + stage["idle_ns"]
            )
            self.assertAlmostEqual(stage["ns"], stage["task_ns"] + stage["overhead_ns"])
            self.assertIsNone(stage["worker_groups"])
            self.assertIsNone(stage["off_worker_items"])
            self.assertTrue(loadings(v, "4", "side")["slot.side"] > 0)
            self.assertFalse(
                any(k.startswith("coord.4.rows.") for k in loadings(v, "4", "side"))
            )
            self.assertEqual(pair(v, v, "4")["decision"], "ABSTAIN")
            self.assertIn("slot.left", loadings(v, "4", "left"))
            self.assertNotIn("slot.left", loadings(v, "4", "right"))
        with self.assertRaises(ValueError):
            pair(project(a), project(a, "duration"), "4")

    def test_fallback(self):
        for name in ("airports-serial", "ion-claims", "ticker-known", "ports-sites"):
            a = read(B / f"validation/traces/{name}.json")
            old = baseline(a)
            new = project(wrap(a))
            self.assertFalse(new["row_schedule"]["replaced"])
            for key in ("ms", "bounds", "stages", "flags"):
                self.assertEqual(new[key], old[key])

    def test_incomplete(self):
        x = sample()
        for mutation in (
            lambda d: d.update(version="2.5.0"),
            lambda d: d.update(row_forks=None),
            lambda d: d["row_forks"].pop("4"),
            lambda d: d["row_forks"]["4"].pop(),
            lambda d: d["row_forks"]["4"][0].__setitem__(0, False),
            lambda d: d["row_forks"]["4"][0].__setitem__(1, 0),
            lambda d: d["prior"]["primary"]["sched"]["4"]["stages"].pop("merge"),
            lambda d: d["prior"]["primary"]["sched"]["4"]["stages"]["rows"].update(
                tasks=0
            ),
            lambda d: d.update(observed_ns=124),
        ):
            trace = deepcopy(x)
            mutation(trace)
            with self.assertRaises((KeyError, ValueError)):
                project(trace)
        with patch("row_cost.SCAN_PRICE", "f" * 64), self.assertRaises(ValueError):
            project(x)

    def test_encoding(self):
        for i in (0, 1, 5, 10, 64):
            for arm in ("plain", "alternate", "runs", "constant", "space", "escape"):
                row = {'"': 13, "\\": False, "\n": 1.6, "🦥": "r", "β": None}
                text = encode(row, i, arm)
                self.assertEqual(json.loads(text), row)
                if i == 0:
                    self.assertEqual(list(json.loads(text)), list(row))

    @unittest.skipUnless(LOCAL.is_file(), "native row census")
    def test_native_parity(self):
        with TemporaryDirectory() as tmp:
            path = Path(tmp) / "reorder.ndjson"
            outputs = set()
            for arm in ("plain", "alternate", "runs", "constant", "space", "escape"):
                rows = [
                    encode({"syntax_δ": i, "bridge": "ready", "z": True}, i, arm)
                    for i in range(265)
                ]
                path.write_text("\n".join(rows) + "\n")
                for p in P:
                    t = census(SPEC, path, int(p), binary=LOCAL)
                    outputs.add(t["schema_hash"])
                    self.assertEqual(sum(x["rows"] for x in t["blocks"]), 265)
            self.assertEqual(len(outputs), 1)

    def test_sweep_and_gates(self):
        rec = sample()
        models = {
            "v25": baseline(rec["prior"]),
            "duration": project(rec, "duration"),
            "v27": project(rec),
        }
        arms = {k: models for k, *_ in study.cases()}
        forecast = {"arms": arms, "pairs": study.actions(arms)}

        def blocks():
            return {
                "bare": {"schema_hash": "c" * 16},
                "recorder": {"schema_hash": "c" * 16},
                "blocks_ms": [[1.4] * 11 for _ in range(3)],
            }

        fake = {k: {p: blocks() for p in P} for k in arms}
        outcome = study.metrics(forecast, fake)
        self.assertFalse(outcome["promote"])
        for m in study.METHODS:
            r = outcome[m]
            self.assertTrue(r["gates"]["parity"])
            self.assertFalse(r["gates"]["coverage"])
            self.assertEqual(r["paired"]["ties"]["abstained"], 120)
            self.assertEqual(r["paired_by_source"]["public"]["all"]["n"], 48)
            self.assertEqual(r["paired_by_source"]["generated"]["all"]["n"], 72)
        order = study.sequence()
        self.assertEqual(len(order[0]), 180)
        self.assertEqual(order[0], order[1][::-1])
        self.assertEqual(order[0], order[2])
        with study.inherited_io():
            self.assertEqual(study.c.sequence(), order)
            self.assertEqual(study.c.RESULT, study.RESULT)
            self.assertEqual(study.prior_lock()["version"], "2.6.0")
        self.assertEqual(study.c.RESULT, study.PRIOR_RESULT)


if __name__ == "__main__":
    unittest.main()
